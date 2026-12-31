use anyhow::{Context, Result, bail};
use atlas_core::util::expand_tilde;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use clap::Args;
use std::path::{Path, PathBuf};

use super::AtlasCommand;
const INSTALL_DIR: &str = ".atlas/bin";

/// A finished step: a green check, then the message. Glyph and color are code; the words are the catalog's.
fn ok(message: &str) -> String {
    Out::stdout().said(Mark::Done, message)
}

/// Something the person should look at, that is not an error.
fn warn(message: &str) -> String {
    Out::stdout().said(Mark::Needs, message)
}

/// A whole line in dim.
fn dim(message: &str) -> String {
    Out::stdout().dim(message)
}

/// A command or path in bold, in a line that is not dim.
fn bold(text: &str) -> String {
    Out::stdout().accent(text)
}

#[derive(Debug, Args)]
pub struct LinkArgs {
    /// Path to the atlas workspace root (default: auto-detected from cwd)
    #[arg(long)]
    pub dir: Option<String>,

    /// Skip `cargo build` before linking (use the existing debug binary as-is)
    #[arg(long = "no-build", action = clap::ArgAction::SetTrue)]
    pub no_build: bool,

    /// Also link Atlas Desktop: build a debug `Atlas.app` and point /Applications/Atlas.app at it
    #[arg(long)]
    pub desktop: bool,
}

#[derive(Debug, Args)]
pub struct UnlinkArgs {}

impl AtlasCommand for LinkArgs {
    async fn run(self) -> Result<()> {
        link(self.dir, !self.no_build, self.desktop).await
    }
}

impl AtlasCommand for UnlinkArgs {
    async fn run(self) -> Result<()> {
        unlink().await
    }
}

// ── helpers ───────────────────────────────────────────────────────────────────

fn install_path() -> Result<PathBuf> {
    let home = dirs::home_dir().context(t!("cmd_link_no_home"))?;
    Ok(home.join(INSTALL_DIR).join(atlas_core::paths::exe("atlas")))
}

/// A file symlink. Windows allows it with Developer Mode on (or as administrator).
fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(target, link).map_err(|e| {
        std::io::Error::new(
            e.kind(),
            t!("cmd_link_symlink_windows", reason = e.to_string()),
        )
    })
}

/// Walk up from `cwd` until we find a `Cargo.toml` that contains `[workspace]`.
pub(crate) fn find_workspace_root() -> Result<PathBuf> {
    let mut dir = std::env::current_dir().context(t!("cmd_link_no_cwd"))?;
    loop {
        let cargo_toml = dir.join("Cargo.toml");
        if cargo_toml.exists() {
            let content = std::fs::read_to_string(&cargo_toml).unwrap_or_default();
            if content.contains("[workspace]") {
                return Ok(dir);
            }
        }
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => bail!("{}", t!("cmd_link_no_workspace")),
        }
    }
}

fn debug_binary(workspace: &Path) -> PathBuf {
    workspace
        .join("target")
        .join("debug")
        .join(atlas_core::paths::exe("atlas"))
}

// ── link ──────────────────────────────────────────────────────────────────────

pub async fn link(dir: Option<String>, build: bool, desktop: bool) -> Result<()> {
    let workspace = match dir {
        Some(d) => PathBuf::from(expand_tilde(&d)),
        None => find_workspace_root()?,
    };

    println!("{}", Out::stdout().said(Mark::Live, &t!("cmd_link_title")));
    println!(
        "  {}",
        t!("cmd_link_workspace", dir = workspace.display().to_string())
    );

    // Optionally build first so the binary is fresh.
    if build {
        // The command being run, not text for a person.
        println!("\n{}", dim("$ cargo build -p atlas-cli"));
        let status = std::process::Command::new("cargo")
            .args(["build", "-p", "atlas-cli"])
            .current_dir(&workspace)
            .status()
            .context(t!("cmd_link_no_cargo"))?;
        if !status.success() {
            bail!("{}", t!("cmd_link_build_failed"));
        }
    }

    let debug_bin = debug_binary(&workspace);
    if !debug_bin.exists() {
        bail!(
            "{}",
            t!(
                "cmd_link_no_debug_binary",
                path = debug_bin.display().to_string()
            )
        );
    }

    let installed = install_path()?;

    // Back up the release binary (so `atlas unlink` can restore it) and swap the link in.
    if let Some(backup) = link_binary(&installed, &debug_bin)? {
        println!(
            "{}",
            ok(&t!(
                "cmd_link_backed_up",
                path = backup.display().to_string()
            ))
        );
    }

    println!(
        "{}",
        ok(&t!(
            "cmd_link_linked",
            link = installed.display().to_string(),
            target = debug_bin.display().to_string()
        ))
    );
    println!();
    println!("  {}", dim(&t!("cmd_link_now_runs_debug")));
    println!(
        "  {}",
        t!(
            "cmd_link_rebuild_anytime",
            command = bold("cargo build -p atlas-cli")
        )
    );
    println!(
        "  {}",
        t!("cmd_link_restore_release", command = bold("atlas unlink"))
    );

    if desktop {
        link_desktop(&workspace, build)?;
    }
    Ok(())
}

/// The debug bundle `cargo tauri build --debug` produces.
fn debug_app(workspace: &Path) -> PathBuf {
    workspace.join("target/debug/bundle/macos/Atlas.app")
}

/// Point the installed `Atlas.app` at the workspace's debug bundle, moving a real
/// install aside (to `~/.atlas/desktop/Atlas.app.backup`) for `atlas unlink`.
fn link_desktop(workspace: &Path, build: bool) -> Result<()> {
    use super::desktop;
    if cfg!(not(target_os = "macos")) {
        bail!("{}", t!("cmd_link_desktop_needs_macos"));
    }
    if build {
        let setup = workspace.join("scripts/setup.ts");
        let st = std::process::Command::new("bun")
            .arg(&setup)
            .arg("--quiet")
            .current_dir(workspace)
            .status()
            .with_context(|| t!("cmd_link_run_failed", path = setup.display().to_string()))?;
        if !st.success() {
            bail!("{}", t!("cmd_link_setup_failed"));
        }
        // The command being run, not text for a person.
        println!(
            "\n{}",
            dim("$ cargo tauri build --debug --bundles app --config tauri.dev.conf.json")
        );
        let st = std::process::Command::new("cargo")
            // tauri.dev.conf.json: the orange Atlas Dev icon and id, so a linked build never looks like a release.
            .args([
                "tauri",
                "build",
                "--debug",
                "--bundles",
                "app",
                "--config",
                "tauri.dev.conf.json",
            ])
            .current_dir(workspace.join("crates/atlas-desktop"))
            .status()
            .context(t!("cmd_link_no_tauri"))?;
        if !st.success() {
            bail!("{}", t!("cmd_link_desktop_build_failed"));
        }
    }
    let app = debug_app(workspace);
    if !app.is_dir() {
        bail!(
            "{}",
            t!("cmd_link_app_missing", path = app.display().to_string())
        );
    }

    if dirs::home_dir().is_some_and(|h| atlas_core::agents::agent_instance_home(&h)) {
        // i18n-ignore: developer message, only ever seen inside an agent instance
        bail!("this is an agent instance: it links no Atlas Desktop on this computer");
    }
    let target = desktop::installed_app().unwrap_or_else(desktop::default_location);
    // Set when a real install was moved to the backup, so a failed link can put it back.
    let mut moved_to_backup = None;
    if desktop::is_symlink(&target) {
        std::fs::remove_file(&target)?;
    } else if target.exists() {
        let backup = desktop::backup_path();
        if let Some(dir) = backup.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // The new backup is made beside the old one and swapped in, so a failed copy keeps the
        // release app an earlier link saved.
        let staged = sibling_tmp(&backup, "new");
        let _ = std::fs::remove_dir_all(&staged);
        // Different volume than /Applications is possible: ditto, then delete.
        let st = std::process::Command::new("/usr/bin/ditto")
            .arg(&target)
            .arg(&staged)
            .status()?;
        if !st.success() {
            let _ = std::fs::remove_dir_all(&staged);
            bail!(
                "{}",
                t!(
                    "cmd_link_backup_failed",
                    path = target.display().to_string()
                )
            );
        }
        let _ = std::fs::remove_dir_all(&backup);
        std::fs::rename(&staged, &backup)
            .with_context(|| t!("cmd_link_save_failed", path = backup.display().to_string()))?;
        std::fs::remove_dir_all(&target)?;
        println!(
            "{}",
            ok(&t!(
                "cmd_link_backed_up",
                path = backup.display().to_string()
            ))
        );
        moved_to_backup = Some(backup);
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if let Err(e) = symlink(&app, &target) {
        // Never leave the machine without an Atlas app because the link could not be made.
        if let Some(backup) = moved_to_backup {
            let _ = std::process::Command::new("/usr/bin/ditto")
                .arg(&backup)
                .arg(&target)
                .status();
        }
        return Err(e).with_context(|| {
            t!(
                "cmd_link_symlink_failed",
                path = target.display().to_string()
            )
        });
    }
    println!(
        "{}",
        ok(&t!(
            "cmd_link_linked",
            link = target.display().to_string(),
            target = app.display().to_string()
        ))
    );
    println!(
        "  {}",
        dim(&t!(
            "cmd_link_rebuild_desktop",
            link = bold("atlas link --desktop"),
            dev = bold("atlas app --dev")
        ))
    );
    Ok(())
}

/// Undo `link_desktop`; no-op when the app is not linked. The backup is restored next to the link
/// first and swapped in by a rename, so a failed restore leaves the link (a working dev app) as it was.
fn unlink_desktop() -> Result<()> {
    use super::desktop;
    let Some(target) = desktop::installed_app().filter(|p| desktop::is_symlink(p)) else {
        return Ok(());
    };
    let backup = desktop::backup_path();
    if backup.is_dir() {
        let staged = sibling_tmp(&target, "restore");
        let _ = std::fs::remove_dir_all(&staged);
        let st = std::process::Command::new("/usr/bin/ditto")
            .arg(&backup)
            .arg(&staged)
            .status()?;
        if !st.success() {
            let _ = std::fs::remove_dir_all(&staged);
            bail!(
                "{}",
                t!(
                    "cmd_link_restore_failed",
                    path = backup.display().to_string()
                )
            );
        }
        let swapped = std::fs::remove_file(&target)
            .and_then(|()| std::fs::rename(&staged, &target))
            .with_context(|| {
                t!(
                    "cmd_link_replace_failed",
                    path = target.display().to_string()
                )
            });
        if let Err(e) = swapped {
            let _ = std::fs::remove_dir_all(&staged);
            return Err(e);
        }
        std::fs::remove_dir_all(&backup)?;
        println!(
            "{}",
            ok(&t!(
                "cmd_link_unlinked_app",
                path = target.display().to_string()
            ))
        );
    } else {
        std::fs::remove_file(&target)?;
        println!(
            "{}",
            warn(&t!(
                "cmd_link_app_link_removed",
                command = bold("atlas app")
            ))
        );
    }
    Ok(())
}

// ── unlink ────────────────────────────────────────────────────────────────────

pub async fn unlink() -> Result<()> {
    // The CLI and the app are independent: a desktop failure must not leave the CLI linked.
    let desktop = unlink_desktop();
    let installed = install_path()?;
    match unlink_binary(&installed)? {
        Unlinked::NotLinked => println!("{}", warn(&t!("cmd_link_not_linked"))),
        Unlinked::Restored => println!(
            "{}",
            ok(&t!(
                "cmd_link_unlinked_binary",
                path = installed.display().to_string()
            ))
        ),
        Unlinked::KeptAsCopy => {
            println!(
                "{}",
                warn(&t!(
                    "cmd_link_kept_as_copy",
                    path = backup_path(&installed).display().to_string()
                ))
            );
            println!(
                "  {}",
                t!(
                    "cmd_link_kept_as_copy_next",
                    path = installed.display().to_string(),
                    command = bold("atlas update")
                )
            );
        }
        Unlinked::Removed => {
            println!("{}", warn(&t!("cmd_link_removed_dangling")));
            println!(
                "  {}",
                t!(
                    "cmd_link_reinstall",
                    command = bold("curl -fsSL https://atlas.codeatlas.com.br/install.sh | sh")
                )
            );
        }
    }
    desktop
}

/// Where `link` keeps the release binary it replaced: `atlas.backup` (`atlas.exe` → `atlas.backup`).
fn backup_path(installed: &Path) -> PathBuf {
    installed.with_extension("backup")
}

fn is_link(p: &Path) -> bool {
    p.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// A sibling name for a file being swapped into `dest`, so the swap is one atomic rename.
fn sibling_tmp(dest: &Path, tag: &str) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{tag}-{}", std::process::id()));
    dest.with_file_name(name)
}

/// Point `installed` at `debug_bin`. The release binary is copied to `atlas.backup` first (never
/// over a symlink, so a second `link` keeps the real backup), and the link replaces `installed`
/// with one rename: at no point is there no `atlas`, and when the link cannot be created
/// (Windows without Developer Mode, a read-only folder) the release binary is exactly where it was.
/// A dangling link from a cleaned build is replaced like any other.
fn link_binary(installed: &Path, debug_bin: &Path) -> Result<Option<PathBuf>> {
    if let Some(dir) = installed.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| t!("cmd_link_create_failed", path = dir.display().to_string()))?;
    }
    let backup = backup_path(installed);
    let backed_up = if installed.exists() && !is_link(installed) {
        std::fs::copy(installed, &backup).with_context(|| {
            t!(
                "cmd_link_backup_failed",
                path = installed.display().to_string()
            )
        })?;
        Some(backup)
    } else {
        None
    };
    let tmp = sibling_tmp(installed, "link");
    let _ = std::fs::remove_file(&tmp);
    symlink(debug_bin, &tmp).with_context(|| {
        t!(
            "cmd_link_symlink_failed",
            path = installed.display().to_string()
        )
    })?;
    if let Err(e) = std::fs::rename(&tmp, installed) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| {
            t!(
                "cmd_link_replace_failed",
                path = installed.display().to_string()
            )
        });
    }
    Ok(backed_up)
}

/// What [`unlink_binary`] did.
#[derive(Debug, PartialEq, Eq)]
enum Unlinked {
    /// `installed` was not a symlink.
    NotLinked,
    /// The release backup is back.
    Restored,
    /// No backup: the link was replaced by a copy of the dev build so `atlas` still runs.
    KeptAsCopy,
    /// No backup and the link pointed at nothing: removed.
    Removed,
}

/// Undo [`link_binary`]. The backup is renamed over the link (one step); without one the link
/// becomes a copy of what it pointed at, because removing it would leave no `atlas` to run
/// `atlas install` with.
fn unlink_binary(installed: &Path) -> Result<Unlinked> {
    if !is_link(installed) {
        return Ok(Unlinked::NotLinked);
    }
    let backup = backup_path(installed);
    if backup.is_file() {
        std::fs::rename(&backup, installed).with_context(|| {
            t!(
                "cmd_link_restore_failed",
                path = backup.display().to_string()
            )
        })?;
        return Ok(Unlinked::Restored);
    }
    if installed.is_file() {
        // `is_file` follows the link: the dev build is still there.
        let tmp = sibling_tmp(installed, "unlink");
        let copied = std::fs::copy(installed, &tmp)
            .with_context(|| {
                t!(
                    "cmd_link_copy_failed",
                    path = installed.display().to_string()
                )
            })
            .and_then(|_| {
                std::fs::rename(&tmp, installed).with_context(|| {
                    t!(
                        "cmd_link_replace_failed",
                        path = installed.display().to_string()
                    )
                })
            });
        if copied.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        copied?;
        return Ok(Unlinked::KeptAsCopy);
    }
    std::fs::remove_file(installed).with_context(|| {
        t!(
            "cmd_link_remove_link_failed",
            path = installed.display().to_string()
        )
    })?;
    Ok(Unlinked::Removed)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// `<tmp>/bin/atlas` (a release binary) and `<tmp>/target/debug/atlas` (the dev build).
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let installed = t.path().join("bin/atlas");
        let dev = t.path().join("target/debug/atlas");
        std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
        std::fs::create_dir_all(dev.parent().unwrap()).unwrap();
        std::fs::write(&installed, "release").unwrap();
        std::fs::write(&dev, "dev").unwrap();
        (t, installed, dev)
    }

    #[test]
    fn link_backs_up_the_release_and_unlink_restores_it() {
        let (t, installed, dev) = setup();
        let backup = link_binary(&installed, &dev).unwrap();
        assert_eq!(backup, Some(backup_path(&installed)));
        assert_eq!(std::fs::read_link(&installed).unwrap(), dev);
        assert_eq!(
            std::fs::read_to_string(backup_path(&installed)).unwrap(),
            "release"
        );

        assert_eq!(unlink_binary(&installed).unwrap(), Unlinked::Restored);
        assert!(!is_link(&installed));
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "release");
        assert_eq!(
            names(installed.parent().unwrap()),
            ["atlas"],
            "no backup or temp left"
        );
        assert_eq!(
            std::fs::read_to_string(&dev).unwrap(),
            "dev",
            "the dev build is untouched"
        );
        drop(t);
    }

    /// Incident class: the old `link` removed the release binary and only then created the symlink,
    /// so a symlink that could not be created (read-only folder, Windows without Developer Mode)
    /// left no `atlas` at all.
    #[test]
    fn a_link_that_cannot_be_created_leaves_the_release_binary_in_place() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return; // root ignores the mode: nothing to demonstrate
        }
        let (_t, installed, dev) = setup();
        let bin = installed.parent().unwrap();
        // The backup copy needs write access; a read-only folder refuses it first, and either
        // way `atlas` must still be the release binary.
        std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = link_binary(&installed, &dev);
        std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err());
        assert!(!is_link(&installed));
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "release");
        assert_eq!(names(bin), ["atlas"], "no temp link left behind");
    }

    /// Incident class: after `cargo clean` the symlink dangles; `exists()` follows it, so the old
    /// code skipped the removal and `symlink` failed with "File exists": no way to relink.
    #[test]
    fn relinking_over_a_dangling_link_works() {
        let (_t, installed, dev) = setup();
        link_binary(&installed, &dev).unwrap();
        std::fs::remove_file(&dev).unwrap(); // cargo clean
        assert!(
            installed.symlink_metadata().is_ok() && !installed.exists(),
            "dangling"
        );
        std::fs::write(&dev, "rebuilt").unwrap();
        let again = link_binary(&installed, &dev).unwrap();
        assert_eq!(
            again, None,
            "a link is never backed up over the real backup"
        );
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "rebuilt");
        assert_eq!(
            std::fs::read_to_string(backup_path(&installed)).unwrap(),
            "release",
            "the real backup survives a second link"
        );
    }

    /// Incident class: `unlink` with no backup removed the symlink and told the user to run
    /// `atlas install`, a command that no longer existed.
    #[test]
    fn unlink_without_a_backup_keeps_a_working_atlas() {
        let (_t, installed, dev) = setup();
        std::fs::remove_file(&installed).unwrap(); // linked on a machine that never had a release
        link_binary(&installed, &dev).unwrap();
        assert!(!backup_path(&installed).exists());
        assert_eq!(unlink_binary(&installed).unwrap(), Unlinked::KeptAsCopy);
        assert!(!is_link(&installed));
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "dev");
        assert_eq!(names(installed.parent().unwrap()), ["atlas"]);
    }

    #[test]
    fn unlink_of_a_dangling_link_without_a_backup_removes_it() {
        let (_t, installed, dev) = setup();
        std::fs::remove_file(&installed).unwrap();
        link_binary(&installed, &dev).unwrap();
        std::fs::remove_file(&dev).unwrap();
        assert_eq!(unlink_binary(&installed).unwrap(), Unlinked::Removed);
        assert!(installed.symlink_metadata().is_err());
    }

    #[test]
    fn unlink_when_not_linked_changes_nothing() {
        let (_t, installed, _dev) = setup();
        assert_eq!(unlink_binary(&installed).unwrap(), Unlinked::NotLinked);
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "release");
        let gone = installed.with_file_name("nope");
        assert_eq!(unlink_binary(&gone).unwrap(), Unlinked::NotLinked);
    }
}
