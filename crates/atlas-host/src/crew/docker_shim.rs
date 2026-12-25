//! `docker` inside a crewmate (#969). A link named `docker` to the `atlas` binary sits first on a crewmate's `PATH` (the
//! installer puts it in the helper's engine directory, as it does `gh`). When it runs:
//!
//! * the owner turned containers on for this crewmate: `DOCKER_HOST` names the crewmate's own daemon, and the real `docker` runs
//!   untouched (`docker compose -f docker-compose.test.yml up -d` and every file of the project work as they are);
//! * they are off: the command fails at once with what is wrong and the command that fixes it, and the owner is told (a
//!   `containers_needed` notice and audit line), so a task that needs containers neither hangs nor fails with the daemon's
//!   own "permission denied" on the host's socket, which says nothing about what to do.
//!
//! Nothing here gives a crewmate the host's Docker: it has no access to that socket, and this never changes it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::github::app::helper::{Endpoint, ask_route};

/// Whether the program was started under the name `docker` (or the standalone `docker-compose`).
pub fn invoked_as(argv0: Option<&std::ffi::OsStr>) -> bool {
    argv0
        .map(Path::new)
        .and_then(Path::file_stem)
        .is_some_and(|s| s == "docker" || s == "docker-compose")
}

/// What the owner reads and the agent sees on stderr when containers are off.
pub const NOT_ENABLED: &str = "docker: containers are not enabled for this crewmate. It has no access to this server's Docker \
(that would be root on the server). The owner gives each crewmate its own, in an isolated network of its own: \
`atlas crew containers <server> <crewmate> on`, or in Atlas Desktop: the crewmate's settings, Containers. \
The owner has been told.";

/// The first `name` on `path` that is not this binary under another name.
fn find_real(name: &str, path: &std::ffi::OsStr, self_exe: &Path) -> Option<PathBuf> {
    // tree-access: this runs as the crewmate (`docker` itself), looking along its own PATH
    let me = std::fs::canonicalize(self_exe).ok();
    std::env::split_paths(path)
        .map(|d| d.join(name))
        // tree-access: as above
        .filter(|c| c.is_file())
        // tree-access: as above
        .find(|c| me.is_none() || std::fs::canonicalize(c).ok() != me)
}

/// Run as `docker`: the exit code.
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let name = std::env::args_os()
        .next()
        .as_deref()
        .map(Path::new)
        .and_then(Path::file_stem)
        .and_then(|s| s.to_str().map(str::to_string))
        .unwrap_or_else(|| "docker".into());
    let enabled = std::env::var("DOCKER_HOST").is_ok_and(|h| !h.is_empty());
    if !enabled {
        // i18n-ignore: stderr of the docker shim, read in the agent's log
        eprintln!("{NOT_ENABLED}");
        tell_the_owner(&args);
        return 1;
    }
    let (Ok(me), Some(path)) = (std::env::current_exe(), std::env::var_os("PATH")) else {
        // i18n-ignore: stderr of the docker shim, read in the agent's log
        eprintln!("{name}: cannot tell where it runs");
        return 127;
    };
    let Some(real) = find_real(&name, &path, &me) else {
        // i18n-ignore: stderr of the docker shim, read in the agent's log
        eprintln!(
            "{name}: the docker CLI is not installed on this server (`atlas crew install --containers` checks it)"
        );
        return 127;
    };
    // tree-access: becomes the real docker as the crewmate; never run by hostd. No window of its own: it runs in the agent's console
    // ast-grep-ignore: child-without-no-window
    let mut cmd = std::process::Command::new(real);
    cmd.args(&args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        // i18n-ignore: stderr of the docker shim, read in the agent's log
        eprintln!("{name}: {e}");
        126
    }
    #[cfg(not(unix))]
    {
        cmd.status().map_or(126, |s| s.code().unwrap_or(1))
    }
}

/// Tell hostd, over the crewmate's own hook endpoint, what it tried; best effort (the error above is already printed).
fn tell_the_owner(args: &[String]) {
    let Some(ep) = Endpoint::from_env(|k| std::env::var(k).ok()) else {
        return;
    };
    // The first words only: what it ran, not what it passed (a compose file's path, an image).
    let what: Vec<&str> = args.iter().take(2).map(String::as_str).collect();
    let body = serde_json::json!({"pane_key": ep.pane_key, "command": what.join(" ")});
    let _ = ask_route(
        &ep,
        "containers_needed",
        &body.to_string(),
        Duration::from_secs(5),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn it_is_recognised_by_the_name_it_was_started_under() {
        for yes in [
            "docker",
            "/usr/local/lib/atlas-crew/engines/docker",
            "docker-compose",
        ] {
            assert!(invoked_as(Some(OsStr::new(yes))), "{yes}");
        }
        for no in ["atlas", "dockerd", "gh", "docker-credential-x"] {
            assert!(!invoked_as(Some(OsStr::new(no))), "{no}");
        }
        assert!(!invoked_as(None));
    }

    #[cfg(unix)]
    #[test]
    fn the_real_docker_is_the_first_one_that_is_not_this_binary() {
        let t = tempfile::tempdir().unwrap();
        let (shims, real) = (t.path().join("shims"), t.path().join("real"));
        std::fs::create_dir_all(&shims).unwrap();
        std::fs::create_dir_all(&real).unwrap();
        let me = t.path().join("atlas");
        std::fs::write(&me, "x").unwrap();
        std::os::unix::fs::symlink(&me, shims.join("docker")).unwrap();
        std::fs::write(real.join("docker"), "real").unwrap();
        let path = std::env::join_paths([&shims, &real]).unwrap();
        assert_eq!(find_real("docker", &path, &me), Some(real.join("docker")));
        let only_shim = std::env::join_paths([&shims]).unwrap();
        assert_eq!(find_real("docker", &only_shim, &me), None);
    }

    #[test]
    fn the_refusal_says_what_is_wrong_and_the_command_that_fixes_it() {
        assert!(NOT_ENABLED.contains("not enabled"));
        assert!(NOT_ENABLED.contains("atlas crew containers"));
        assert!(NOT_ENABLED.contains("owner has been told"));
    }
}
