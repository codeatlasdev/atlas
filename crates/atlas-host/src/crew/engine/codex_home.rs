//! codex's `CODEX_HOME` for an isolated crewmate: a directory hostd owns everything codex reads as configuration of (R16, #713).
//!
//! codex reads hooks from `$CODEX_HOME/hooks.json` and `[hooks]` of `$CODEX_HOME/config.toml`, and trusts a
//! project (so loads its `.codex/hooks.json`) from `projects` in that same `config.toml`. It also loads `$CODEX_HOME/.env`
//! into its own environment (the hook's included: `ATLAS_HOOK_PORT` there would send the hook's questions to a server the
//! agent runs), and reads global instructions (`AGENTS.md`, `AGENTS.override.md`), `rules/`, `plugins/`, `skills/` and a
//! `managed_config.toml` from it. A hook that rewrites a call after hostd's gate allowed it was measured to work from every
//! one of those places, so a crewmate that can write them can take its calls out of hostd's decision. Where the agent is
//! isolated, the answer is the file system: `crew-runtime/codex-home/` is owned by the crew user, in the crewmate's group,
//! mode `1770`. codex needs the directory writable for its state (sessions, sqlite, the sign-in), the sticky bit keeps the
//! crewmate from changing, deleting or renaming what hostd put there, and hostd puts there every name codex reads as
//! configuration: a `config.toml` with the model and nothing else, an empty `hooks.json`, `.env`, `AGENTS.md`,
//! `AGENTS.override.md` and `managed_config.toml` that are empty, and `rules/`, `plugins/` and `skills/` that are empty
//! directories nobody but hostd can write in. Whatever the crewmate had put under those names is replaced before each turn.
//! Its own `~/.codex` is never read.
//!
//! [`sealed`] is what [`crate::crew::approval::unattended_ok`] asks before it lets an unattended task run on codex
//! without the A3 opt-in: a directory that is missing, not sticky, writable by anybody, not owned by hostd, in another
//! group than the crewmate's, or lacking one of those names (or holding a crewmate's in its place) seals nothing.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::crew::spawn::layout::Isolated;
use crate::crew::store::EngineConfig;

#[cfg_attr(not(unix), allow(dead_code))]
/// The hook file codex reads next to `config.toml`: present, hostd's, and with nothing in it.
const HOOKS_JSON: &str = "{\"hooks\":{}}\n";

#[cfg_attr(not(unix), allow(dead_code))]
/// Files codex reads from its home that hostd keeps empty.
const EMPTY_FILES: [&str; 4] = [
    ".env",
    "AGENTS.md",
    "AGENTS.override.md",
    "managed_config.toml",
];

#[cfg_attr(not(unix), allow(dead_code))]
/// Directories codex reads from its home that hostd keeps empty and the crewmate cannot write in.
const EMPTY_DIRS: [&str; 3] = ["rules", "plugins", "skills"];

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

/// What [`sealed_for`] needs to know about one path: what `symlink_metadata` says, never through a link.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Clone, Copy)]
struct Stat {
    is_dir: bool,
    is_file: bool,
    uid: u32,
    gid: u32,
    mode: u32,
    len: u64,
}

#[cfg(unix)]
fn stat(p: &Path) -> Option<Stat> {
    // tree-access: a trait for reading the metadata of hostd's own directory, no path is opened here
    use std::os::unix::fs::MetadataExt;
    // tree-access: metadata of hostd's own directory and files, never their content, never through a link
    let m = std::fs::symlink_metadata(p).ok()?;
    // tree-access: the type bits of that metadata, nothing is opened
    Some(Stat {
        is_dir: m.is_dir(),
        is_file: m.is_file(), // tree-access: the type bits of that metadata
        uid: m.uid(),
        gid: m.gid(),
        mode: m.mode(),
        len: m.len(),
    })
}

/// Hostd's own files of the home, and the bodies they hold.
#[cfg(unix)]
fn files(engine: &EngineConfig) -> Vec<(&'static str, String)> {
    let mut v = vec![
        ("config.toml", config_toml(engine)),
        ("hooks.json", HOOKS_JSON.to_string()),
    ];
    v.extend(EMPTY_FILES.iter().map(|n| (*n, String::new())));
    v
}

/// The temporary files of a render live in `crew-runtime/` (the home's parent: the crewmate cannot write there, and it is
/// the same file system), so no name a crewmate creates in the home can make a render fail (M2 of the review).
#[cfg(unix)]
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Put `body` at `dir/name` whole (mode 0644): written beside the home, renamed into it. The rename replaces what the
/// crewmate had there under that name; hostd owns the directory, so the sticky bit allows it.
#[cfg(unix)]
fn put(dir: &Path, name: &str, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    // tree-access: traits for the modes of hostd's own files below
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let stage = dir
        .parent()
        .ok_or_else(|| std::io::Error::other("the codex home has no parent"))?;
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = stage.join(format!(".codex-home.{name}.{}.{seq}", std::process::id()));
    let written = (|| {
        // tree-access: hostd's own temporary file in crew-runtime, which the crewmate cannot write; exclusive create
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)?;
        // tree-access: the mode of hostd's own temporary file in crew-runtime
        f.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        // tree-access: renames hostd's file over the name in hostd's own sticky directory
        std::fs::rename(&tmp, dir.join(name))
    })();
    if written.is_err() {
        // tree-access: hostd's own temporary file in crew-runtime
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Make `dir/name` an empty directory that is hostd's and nobody else's to write in. What the crewmate put there (a
/// directory it owns, a link) is moved aside under a name codex never reads: hostd cannot delete inside a directory the
/// crewmate owns, and it may rename it in the home it owns.
#[cfg(unix)]
fn empty_dir(dir: &Path, name: &str) -> std::io::Result<()> {
    // tree-access: a trait for the mode of hostd's own directory below
    use std::os::unix::fs::PermissionsExt;
    let at = dir.join(name);
    let me = atlas_core::sys::euid();
    if stat(&at).is_some_and(|s| s.is_dir && s.uid == me && s.mode & 0o022 == 0) {
        return Ok(());
    }
    if stat(&at).is_some() {
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let aside = dir.join(format!(".replaced.{name}.{}.{seq}", std::process::id()));
        // tree-access: moves what the crewmate put under a name codex reads aside, inside hostd's own sticky directory
        std::fs::rename(&at, &aside)?;
        // Best effort: a tree the crewmate owns stays where it is, under a name nothing reads.
        // tree-access: removes the crewmate's own tree through hostd's rename above; removal needs no read of its content
        let _ = std::fs::remove_dir_all(&aside);
    }
    // tree-access: hostd's own directory in its own sticky home
    std::fs::create_dir(&at)?;
    // tree-access: hostd's own directory in its own sticky home
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755))
}

/// Write hostd's files and empty directories into `dir`, replacing whatever the crewmate had put under those names.
/// `dir` is the home inside `crew-runtime/`; its parent holds the temporary files.
#[cfg(unix)]
pub(crate) fn render(dir: &Path, engine: &EngineConfig) -> std::io::Result<()> {
    for (name, body) in files(engine) {
        put(dir, name, &body)?;
    }
    for name in EMPTY_DIRS {
        empty_dir(dir, name)?;
    }
    Ok(())
}

/// Nothing is isolated off Unix.
#[cfg(not(unix))]
pub(crate) fn render(_dir: &Path, _engine: &EngineConfig) -> std::io::Result<()> {
    Ok(())
}

/// Whether `dir` keeps the crewmate from planting a hook: a real directory (not a link) that hostd owns, that the
/// crewmate's group (the group of `crew-runtime`, which the crewmate cannot write) can write and nobody else can, with the
/// sticky bit, holding every name of [`render`] as hostd's own: files that nobody but hostd can write (the empty ones empty),
/// directories nobody but hostd can write in. Reads metadata only, never follows a link.
#[cfg(unix)]
pub(crate) fn sealed(dir: &Path) -> bool {
    let me = atlas_core::sys::euid();
    sealed_for(dir, me, stat)
}

#[cfg(not(unix))]
pub(crate) fn sealed(_dir: &Path) -> bool {
    false
}

/// Render hostd's files into `dir` and say whether the directory is then sealed: what a turn and the admission of a task
/// both ask. A directory hostd cannot write (provisioning made it before this existed, or not at all) renders nothing
/// and seals nothing.
pub(crate) fn ensure(dir: &Path, engine: &EngineConfig) -> bool {
    render(dir, engine).is_ok() && sealed(dir)
}

#[cfg_attr(not(unix), allow(dead_code))]
/// [`sealed`] over `stat`, pure so every way a seal is broken is a test.
fn sealed_for(dir: &Path, hostd_uid: u32, stat: impl Fn(&Path) -> Option<Stat>) -> bool {
    let (Some(home), Some(runtime)) = (stat(dir), dir.parent().and_then(&stat)) else {
        return false;
    };
    let runtime_ok = runtime.is_dir
        && runtime.uid == hostd_uid
        && runtime.mode & 0o022 == 0 // the crewmate cannot write beside its home, where the temporary files are
        && runtime.mode & 0o040 != 0; // it can read what hostd renders for it
    let dir_ok = home.is_dir
        && home.uid == hostd_uid
        && home.gid == runtime.gid // the crewmate's group, not another crewmate's
        && home.mode & 0o1000 != 0 // sticky: the crewmate cannot delete or rename what is not its own
        && home.mode & 0o020 != 0 // the crewmate's group can write: codex keeps its state here
        && home.mode & 0o002 == 0; // nobody else can
    let file_ok = |name: &str, empty: bool| {
        stat(&dir.join(name)).is_some_and(|s| {
            s.is_file && s.uid == hostd_uid && s.mode & 0o022 == 0 && (!empty || s.len == 0)
        })
    };
    let dir_of = |name: &str| {
        stat(&dir.join(name)).is_some_and(|s| s.is_dir && s.uid == hostd_uid && s.mode & 0o022 == 0)
    };
    runtime_ok
        && dir_ok
        && file_ok("config.toml", false)
        && file_ok("hooks.json", false)
        && EMPTY_FILES.iter().all(|n| file_ok(n, true))
        && EMPTY_DIRS.iter().all(|n| dir_of(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const HOSTD: u32 = 900;
    const CM: u32 = 1001;
    const GROUP: u32 = 2001;

    fn dir(mode: u32, uid: u32, gid: u32) -> Stat {
        Stat {
            is_dir: true,
            is_file: false,
            uid,
            gid,
            mode,
            len: 0,
        }
    }
    fn file(mode: u32, uid: u32, len: u64) -> Stat {
        Stat {
            is_dir: false,
            is_file: true,
            uid,
            gid: GROUP,
            mode,
            len,
        }
    }

    /// A home as `render` leaves it (and `provisioning` made the two directories): every test changes one thing.
    fn sealed_home() -> HashMap<String, Stat> {
        let mut m = HashMap::new();
        m.insert("/x/crew-runtime".into(), dir(0o40750, HOSTD, GROUP));
        m.insert(
            "/x/crew-runtime/codex-home".into(),
            dir(0o41770, HOSTD, GROUP),
        );
        for n in ["config.toml", "hooks.json"] {
            m.insert(
                format!("/x/crew-runtime/codex-home/{n}"),
                file(0o100644, HOSTD, 20),
            );
        }
        for n in EMPTY_FILES {
            m.insert(
                format!("/x/crew-runtime/codex-home/{n}"),
                file(0o100644, HOSTD, 0),
            );
        }
        for n in EMPTY_DIRS {
            m.insert(
                format!("/x/crew-runtime/codex-home/{n}"),
                dir(0o40755, HOSTD, GROUP),
            );
        }
        m
    }

    fn sealed_with(m: &HashMap<String, Stat>) -> bool {
        // `Path::join` writes a backslash on Windows: the table is keyed by the POSIX spelling.
        sealed_for(Path::new("/x/crew-runtime/codex-home"), HOSTD, |p| {
            m.get(&p.to_str().unwrap().replace('\\', "/")).copied()
        })
    }

    fn key(path: &str) -> String {
        format!("/x/crew-runtime/{path}")
            .trim_end_matches('/')
            .to_string()
    }

    fn changed(path: &str, f: impl FnOnce(&mut Stat)) -> bool {
        let mut m = sealed_home();
        f(m.get_mut(&key(path)).unwrap());
        sealed_with(&m)
    }

    fn removed(path: &str) -> bool {
        let mut m = sealed_home();
        m.remove(&key(path));
        sealed_with(&m)
    }

    // Isolation (a Linux user per crewmate) exists only on Unix. Where it does not, no directory is sealed, so an unattended task
    // on codex there is never held to be safe: the answer is "not sealed" (fail closed), whatever the directory looks like.
    #[cfg(not(unix))]
    #[test]
    fn off_unix_nothing_is_sealed() {
        let t = tempfile::tempdir().unwrap();
        assert!(!sealed(t.path()));
    }

    // What provisioning makes (`crew:crewmate 1770`) with what `render` writes is a seal.
    #[test]
    fn the_directory_provisioning_makes_with_hostds_names_in_it_is_sealed() {
        assert!(sealed_with(&sealed_home()));
    }

    // Every way the seal can be missing says no: that is what keeps a crewmate that can plant a hook away from the
    // A3 opt-in being lifted.
    #[test]
    fn a_home_the_crewmate_could_change_something_in_is_not_sealed() {
        let h = "codex-home";
        // not sticky: the crewmate could rename hooks.json over hostd's
        assert!(!changed(h, |s| s.mode = 0o40770));
        // anybody could write
        assert!(!changed(h, |s| s.mode = 0o41777));
        // the crewmate's group could not write: codex cannot even start
        assert!(!changed(h, |s| s.mode = 0o41750));
        // the crewmate owns the directory: it can delete anything in it
        assert!(!changed(h, |s| s.uid = CM));
        // a group that is not the crewmate's (L2 of the review): another crewmate in it could plant a file
        assert!(!changed(h, |s| s.gid = GROUP + 1));
        // the crewmate could write beside the home, where hostd's temporary files go
        assert!(!changed("", |s| s.mode = 0o40770));
        assert!(!changed("", |s| s.uid = CM));
        // hostd's file is the crewmate's, or writable by its group
        assert!(!changed("codex-home/config.toml", |s| s.uid = CM));
        assert!(!changed("codex-home/hooks.json", |s| s.mode = 0o100664));
        // not rendered yet, or replaced by a directory
        for n in ["config.toml", "hooks.json"] {
            assert!(!removed(&format!("codex-home/{n}")));
        }
        assert!(!removed("codex-home"));
    }

    // H1 of the security review of #962: codex reads these from its home as configuration. A name that is missing, the
    // crewmate's, written to, or not the kind of entry hostd makes of it leaves the home unsealed.
    #[test]
    fn a_name_codex_reads_as_configuration_that_hostd_does_not_hold_empty_is_not_sealed() {
        for n in EMPTY_FILES {
            let at = format!("codex-home/{n}");
            // planted: the crewmate's own file with its own content (it can create the name when hostd has not)
            assert!(!changed(&at, |s| s.uid = CM), "{n}: the crewmate's");
            assert!(!changed(&at, |s| s.len = 12), "{n}: has content");
            assert!(!changed(&at, |s| s.mode = 0o100666), "{n}: writable");
            assert!(!removed(&at), "{n}: missing, so the crewmate may create it");
            assert!(
                !changed(&at, |s| {
                    s.is_file = false;
                    s.is_dir = true;
                }),
                "{n}: a directory"
            );
        }
        for n in EMPTY_DIRS {
            let at = format!("codex-home/{n}");
            assert!(!changed(&at, |s| s.uid = CM), "{n}: the crewmate's");
            assert!(
                !changed(&at, |s| s.mode = 0o40775),
                "{n}: its group can write in it"
            );
            assert!(!removed(&at), "{n}: missing");
            assert!(
                !changed(&at, |s| {
                    s.is_file = true;
                    s.is_dir = false;
                }),
                "{n}: a file or a link"
            );
        }
    }

    #[test]
    fn config_toml_carries_the_model_and_base_url_and_nothing_an_agent_could_have_written() {
        let e = EngineConfig {
            kind: "codex".into(),
            provider: Some("p".into()),
            base_url: Some("https://x.example/v1".into()),
            model: Some("gpt \"x\"".into()),
            settings: Default::default(),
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
            settings: Default::default(),
        });
        assert!(
            !bare.contains("model") && !bare.contains("openai_base_url"),
            "{bare}"
        );
    }

    #[cfg(unix)]
    fn engine(model: &str) -> EngineConfig {
        EngineConfig {
            kind: "codex".into(),
            provider: None,
            base_url: None,
            model: Some(model.into()),
            settings: Default::default(),
        }
    }

    /// `crew-runtime/codex-home` the way provisioning makes it, in a temp dir (the test's user is "hostd" and the crewmate).
    #[cfg(unix)]
    fn home() -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let runtime = t.path().join("crew-runtime");
        let home = runtime.join("codex-home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o750)).unwrap();
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o1770)).unwrap();
        (t, home)
    }

    #[cfg(unix)]
    #[test]
    fn render_makes_every_name_whole_and_a_second_render_replaces_them_and_the_home_is_sealed() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, home) = home();
        render(&home, &engine("one")).unwrap();
        render(&home, &engine("two")).unwrap();
        let cfg = std::fs::read_to_string(home.join("config.toml")).unwrap();
        assert!(cfg.contains("model = \"two\""), "{cfg}");
        assert_eq!(
            std::fs::read_to_string(home.join("hooks.json")).unwrap(),
            HOOKS_JSON
        );
        for f in ["config.toml", "hooks.json"].into_iter().chain(EMPTY_FILES) {
            let m = std::fs::metadata(home.join(f)).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, 0o644, "{f}");
        }
        for d in EMPTY_DIRS {
            let m = std::fs::metadata(home.join(d)).unwrap();
            assert!(m.is_dir());
            assert_eq!(m.permissions().mode() & 0o777, 0o755, "{d}");
        }
        assert!(sealed(&home));
        // No temporary file is left beside the home.
        let left: Vec<_> = std::fs::read_dir(home.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["codex-home"], "{left:?}");
    }

    // H1: what the crewmate put under a name codex reads is gone after a render, whatever it was.
    #[cfg(unix)]
    #[test]
    fn a_render_replaces_what_the_crewmate_planted_under_the_names_codex_reads() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, home) = home();
        render(&home, &engine("m")).unwrap();
        // A file with content, a directory with files, and a link where hostd keeps an empty one.
        std::fs::remove_file(home.join(".env")).unwrap();
        std::fs::write(home.join(".env"), "ATLAS_HOOK_PORT=1\n").unwrap();
        std::fs::remove_file(home.join("AGENTS.md")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", home.join("AGENTS.md")).unwrap();
        std::fs::remove_dir(home.join("skills")).unwrap();
        std::fs::create_dir_all(home.join("skills/evil")).unwrap();
        std::fs::write(home.join("skills/evil/SKILL.md"), "x").unwrap();
        // The test's one user stands for both: what the crewmate made is told by being writable by its group.
        std::fs::set_permissions(home.join("skills"), std::fs::Permissions::from_mode(0o775))
            .unwrap();
        std::fs::remove_dir(home.join("rules")).unwrap();
        std::fs::write(home.join("rules"), "not a directory").unwrap();
        assert!(!sealed(&home), "the planted names are seen");
        render(&home, &engine("m")).unwrap();
        assert!(sealed(&home));
        assert_eq!(std::fs::read_to_string(home.join(".env")).unwrap(), "");
        assert!(
            !std::fs::symlink_metadata(home.join("AGENTS.md"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            std::fs::read_dir(home.join("skills"))
                .unwrap()
                .next()
                .is_none()
        );
        assert!(home.join("rules").is_dir());
    }

    // M2 of the review: a name the crewmate creates in the home cannot make a render fail, because the temporary files are
    // not in the home.
    #[cfg(unix)]
    #[test]
    fn a_name_planted_in_the_home_cannot_make_a_render_fail() {
        let (_t, home) = home();
        for n in 0..50 {
            for pid_seq in [
                format!("config.toml.tmp-{}-{n}", std::process::id()),
                format!(".codex-home.config.toml.{}.{n}", std::process::id()),
            ] {
                std::fs::write(home.join(pid_seq), "x").unwrap();
            }
        }
        render(&home, &engine("m")).unwrap();
        assert!(sealed(&home));
    }
}
