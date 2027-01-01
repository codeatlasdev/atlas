//! A build that is not installed (a debug build, or one run from cargo's `target/`) uses no HOME it was not given.
//! Incident: a debug build relaunched with an empty environment opened the user's real `~/.atlas` beside his
//! installed app and rewrote his registry and workspace (#1439 walk).

use std::path::Path;

use crate::agent_mode::Mode;

/// Set by `bun run desktop:dev` (a person's own window, on a HOME it prepares) and by the headless CI checks.
pub const ALLOW: &str = "ATLAS_ALLOW_HOME";

/// Why this process must not start, `None` when it may. Asked before anything opens or writes.
pub fn refusal() -> Option<String> {
    let exe = std::env::current_exe().unwrap_or_default();
    refused(
        &exe,
        cfg!(debug_assertions),
        Mode::current(),
        dirs::home_dir().as_deref(),
        std::env::var(ALLOW).is_ok_and(|v| v == "1"),
    )
    .then(|| {
        // i18n-ignore: developer builds only, printed before anything (the language lives in HOME)
        format!(
            "atlas-desktop: refusing to start: {} is not an installed build and would use your real ~/.atlas.\n\
             For an isolated instance run `bun run desktop:agent`; `bun run desktop:dev` opens a window with hot reload (it sets {ALLOW}=1).",
            exe.display()
        )
    })
}

fn refused(exe: &Path, debug: bool, mode: Mode, home: Option<&Path>, allowed: bool) -> bool {
    let installed = exe.starts_with("/Applications")
        || home.is_some_and(|h| exe.starts_with(h.join("Applications")));
    // Cargo marks its target directory with a CACHEDIR.TAG, wherever it is.
    let from_cargo = exe.ancestors().any(|d| d.join("CACHEDIR.TAG").is_file());
    // An agent instance lives in its own `atlas-agent-<name>/home` (`atlas desktop --agent`).
    let own_home = mode == Mode::Agent
        && home
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|d| d.to_string_lossy().starts_with("atlas-agent-"));
    !installed && (debug || from_cargo) && !own_home && !allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_checkout_build_on_a_home_it_was_not_given_is_refused() {
        let target = tempfile::tempdir().unwrap();
        std::fs::write(target.path().join("CACHEDIR.TAG"), "").unwrap();
        let built = target
            .path()
            .join("release/bundle/macos/Atlas.app/Contents/MacOS/atlas-desktop");
        let user = Some(Path::new("/Users/dev"));
        let agent = Some(Path::new("/private/tmp/atlas-agent-a1/home"));
        let installed = Path::new("/Applications/Atlas.app/Contents/MacOS/atlas-desktop");
        let downloaded = Path::new("/Users/dev/Downloads/Atlas.app/Contents/MacOS/atlas-desktop");

        // People's builds: installed (debug or not) and a downloaded release.
        assert!(!refused(installed, false, Mode::User, user, false));
        assert!(!refused(installed, true, Mode::User, user, false));
        assert!(!refused(downloaded, false, Mode::User, user, false));
        // A checkout's builds, debug or release.
        assert!(refused(&built, false, Mode::User, user, false));
        assert!(refused(downloaded, true, Mode::User, user, false));
        assert!(!refused(&built, true, Mode::User, user, true));
        // An agent instance, only on its own home.
        assert!(!refused(&built, true, Mode::Agent, agent, false));
        assert!(refused(&built, true, Mode::Agent, user, false));
        assert!(refused(&built, true, Mode::User, agent, false));
    }
}
