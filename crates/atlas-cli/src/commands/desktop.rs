//! `atlas app`: open Atlas Desktop, installing the release that matches this CLI
//! when it is missing. The app ships as a release asset next to the CLI tarball
//! (`Atlas-<version>-<platform>.app.tar.gz` on macOS, `Atlas-<version>-<platform>.AppImage` on
//! Linux, see `desktop_linux.rs`, `Atlas-<version>-<platform>-setup.exe` on Windows, see
//! `desktop_windows.rs`), downloaded and checksum-verified like `atlas update`.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::Args;

use super::AtlasCommand;
use super::release::{REPO, download_verified};
use super::self_update::{current_platform, current_version};
use super::update_core;

#[cfg(target_os = "macos")]
const APP: &str = "Atlas.app";

#[derive(Debug, Args)]
pub struct DesktopArgs {
    /// Download and install the app even when one is installed (repairs or switches versions)
    #[arg(long)]
    pub install: bool,

    /// Install the newest published release instead of the one matching this CLI
    #[arg(long, requires = "install")]
    pub latest: bool,

    /// Install from a local `.app` or `.app.tar.gz` instead of downloading
    #[arg(long, value_name = "PATH", conflicts_with = "latest")]
    pub from: Option<PathBuf>,

    /// Install/update only; do not launch the app
    #[arg(long)]
    pub no_open: bool,

    /// Linux: install the AppImage even on a distro that has a native package (`.deb`, `.rpm`, Arch)
    #[arg(long, hide = !cfg!(target_os = "linux"))]
    pub appimage: bool,

    /// Linux: do not ask before installing the distro package as root (the password prompt remains)
    #[arg(long, short = 'y', hide = !cfg!(target_os = "linux"))]
    pub yes: bool,

    /// Run the app from source with hot reload (`bun run desktop:dev`, inside the atlas repo)
    #[arg(long, conflicts_with_all = ["install", "from", "sync"])]
    pub dev: bool,

    /// Print where the app is installed, its version and whether it is linked, then exit
    #[arg(long, conflicts_with_all = ["install", "from", "dev", "sync", "agent"])]
    pub status: bool,

    /// Start an isolated instance for an agent (own HOME, hostd and debug socket; never on your desktop), print its
    /// socket and exit. Debug builds only; drive it with `ATLAS_DEBUG_SOCK=<socket> atlas app debug …`
    #[arg(long, conflicts_with_all = ["install", "from", "dev", "sync", "latest", "no_open"])]
    pub agent: bool,

    /// With --agent: name the instance (default a1, a2, …); with --stop: the one to stop
    #[arg(long, value_name = "NAME", requires = "agent")]
    pub name: Option<String>,

    /// With --agent: seed the instance's HOME with your display settings only (no servers, hosts, projects or tokens)
    #[arg(long, requires = "agent")]
    pub scratch: bool,

    /// Stop agent instances: `--agent --stop` stops all of them, `--agent --stop --name a1` that one
    #[arg(long, requires = "agent")]
    pub stop: bool,

    /// With --agent --name: quit that instance the way a user does and start it again, keeping its HOME, hostd and
    /// environment
    #[arg(long, requires_all = ["agent", "name"], conflicts_with_all = ["stop", "scratch", "gc"])]
    pub restart: bool,

    /// With --agent: delete the WebKit stores left by agent instances that no longer exist
    #[arg(long, requires = "agent", conflicts_with_all = ["stop", "name", "scratch"])]
    pub gc: bool,

    /// Bring an installed app to this CLI's version (run by `atlas update`); never installs fresh
    #[arg(long, hide = true)]
    pub sync: bool,

    #[command(subcommand)]
    pub sub: Option<DesktopSub>,
}

#[derive(Debug, clap::Subcommand)]
pub enum DesktopSub {
    /// Open a file in the editor tab
    Open(super::wt::OpenArgs),
    /// Open the Diff tab for a worktree
    Diff(super::wt::DiffArgs),
    /// Control the Atlas Desktop embedded browser: goto, snapshot, click, fill, screenshot
    Browser(super::wt::BrowserArgs),
    /// Inspect a running debug build (console, CSP, eval, screenshot) — for agents
    #[command(subcommand)]
    Debug(super::desktop_debug::DebugCmd),
    /// Record or screenshot the app window natively, without focusing the app (any build)
    #[command(subcommand)]
    Capture(super::desktop_capture::CaptureCmd),
    /// Run a capture script inside the app and write video + timeline.json
    Record(super::desktop_capture::RecordArgs),
}

impl DesktopSub {
    /// Answers to scripts and agents: no update notice.
    pub fn is_quiet(&self) -> bool {
        matches!(self, Self::Open(_) | Self::Diff(_) | Self::Browser(_))
    }
}

impl AtlasCommand for DesktopArgs {
    async fn run(self) -> Result<()> {
        match self.sub {
            Some(DesktopSub::Open(a)) => return a.run().await,
            Some(DesktopSub::Diff(a)) => return a.run().await,
            Some(DesktopSub::Browser(a)) => return a.run().await,
            Some(DesktopSub::Debug(cmd)) => return super::desktop_debug::run(cmd),
            Some(DesktopSub::Capture(cmd)) => return super::desktop_capture::run(cmd),
            Some(DesktopSub::Record(a)) => return super::desktop_capture::record(a),
            None => {}
        }
        if self.agent {
            // Nothing opens a window from a login that is over: hostd starts the instance in the one that is open.
            let opens = !(self.stop || self.gc);
            if opens && atlas_core::sys::login_ended() {
                return super::term_run::myself().await;
            }
            if let Some(name) = self.name.as_deref().filter(|_| self.restart) {
                return restart_agent(name);
            }
            return agent(self.stop, self.gc, self.name, self.scratch);
        }
        if self.dev {
            return dev();
        }
        let in_instance =
            dirs::home_dir().is_some_and(|h| atlas_core::agents::agent_instance_home(&h));
        #[cfg(target_os = "macos")]
        if !in_instance {
            recover_interrupted_swap();
        }
        let installed = installed_app();
        if self.status {
            return status(installed.as_deref());
        }
        if self.sync {
            return sync(installed.as_deref()).await;
        }
        if in_instance {
            // i18n-ignore: developer message, only ever seen inside an agent instance
            bail!(
                "this is an agent instance: it installs and opens no Atlas Desktop on this computer"
            );
        }
        // Linux: a distro package's app is opened as is; its package manager updates it.
        if installed.is_none()
            && !self.install
            && !self.appimage
            && self.from.is_none()
            && let Some(pkg) = atlas_core::paths::packaged_app()
        {
            if !self.no_open {
                open(&pkg, &[])?;
            }
            return Ok(());
        }
        // Linux on a distro with a release package (#267): the first install is that package, not the
        // AppImage, after the same confirmation and escalation `atlas update` uses. Anything that keeps
        // the package from installing (no confirmation, a refusal, a failure) falls through to the AppImage.
        #[cfg(target_os = "linux")]
        if installed.is_none()
            && !self.appimage
            && self.from.is_none()
            && let Some(pm) = super::desktop_linux::native_manager()
        {
            let version = if self.latest {
                latest_release()?
            } else {
                current_version().to_string()
            };
            if let Some(app) = super::desktop_linux::install_package(pm, &version, self.yes) {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                    atlas_i18n::t!("desktop_pkg_installed", path = app.display().to_string())
                );
                if !self.no_open {
                    open(&app, &[])?;
                }
                return Ok(());
            }
        }
        let target = installed.clone().unwrap_or_else(default_location);
        if self.install || self.from.is_some() || installed.is_none() {
            if is_symlink(&target) {
                bail!(
                    "{}",
                    t!(
                        "cmd_desktop_linked_to_dev",
                        path = target.display().to_string()
                    )
                );
            }
            // Keeps the downloaded tarball alive until the install is done.
            let mut _download_dir = None;
            let (source, version) = match self.from {
                Some(p) => (p, None),
                None => {
                    if let Some(why) = no_desktop_build(atlas_i18n::lang(), &current_platform()) {
                        bail!("{why}");
                    }
                    let version = if self.latest {
                        latest_release()?
                    } else {
                        current_version().to_string()
                    };
                    let (dir, tarball) = download(&version)?;
                    _download_dir = Some(dir);
                    (tarball, Some(version))
                }
            };
            install_app(&source, &target, version.as_deref())?;
            let path = target.display().to_string();
            let line = match app_version(&target) {
                Some(version) => t!(
                    "cmd_desktop_installed_version",
                    path = path,
                    version = version
                ),
                None => t!("desktop_pkg_installed", path = path),
            };
            println!(
                "  {} {line}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done)
            );
        }
        if !self.no_open {
            open(&target, &[])?;
        }
        Ok(())
    }
}

// ── locations ─────────────────────────────────────────────────────────────────

pub(crate) use atlas_core::paths::installed_app;

/// Where a fresh install goes: `/Applications` when writable, else `~/Applications`
/// (Linux: `~/.local/bin/atlas-desktop`; Windows: `%LOCALAPPDATA%\Atlas\atlas-desktop.exe`).
#[cfg(target_os = "linux")]
pub(crate) fn default_location() -> PathBuf {
    atlas_core::paths::linux_app(&dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")))
}

#[cfg(windows)]
pub(crate) fn default_location() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_default();
    atlas_core::paths::windows_app(&atlas_core::paths::local_app_data(&home))
}

#[cfg(target_os = "macos")]
pub(crate) fn default_location() -> PathBuf {
    let sys = Path::new("/Applications");
    let probe = sys.join(format!(".atlas-probe-{}", std::process::id()));
    let writable = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    if writable {
        sys.join(APP)
    } else {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("/"))
            .join("Applications")
            .join(APP)
    }
}

/// Where `atlas link --desktop` keeps the release app it replaced.
pub(crate) fn backup_path() -> PathBuf {
    atlas_core::paths::atlas_home()
        .join("desktop")
        .join("Atlas.app.backup")
}

pub(crate) fn is_symlink(p: &Path) -> bool {
    p.symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
}

#[cfg(target_os = "linux")]
pub(crate) fn app_version(app: &Path) -> Option<String> {
    super::desktop_linux::app_version(app)
}

#[cfg(windows)]
pub(crate) fn app_version(app: &Path) -> Option<String> {
    super::desktop_windows::app_version(app)
}

/// `CFBundleShortVersionString` of an installed bundle.
#[cfg(target_os = "macos")]
pub(crate) fn app_version(app: &Path) -> Option<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(crate) fn asset_name(version: &str) -> String {
    let ext = if cfg!(target_os = "macos") {
        ".app.tar.gz"
    } else if cfg!(windows) {
        "-setup.exe"
    } else {
        ".AppImage"
    };
    format!("Atlas-{version}-{}{ext}", current_platform())
}

/// Platforms `release.yml` builds Atlas Desktop for (`build`, `build-linux`, `build-windows`): the same set
/// `generate-manifest.py` lists a `desktop` asset for (pinned by `scripts/release-platforms.test.ts`).
const DESKTOP_PLATFORMS: [&str; 3] = [
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
];

/// Why the release has no Atlas Desktop for `platform` (a target triple as [`current_platform`] names it),
/// `None` when it has one, worded in `lang`. Asking for the asset anyway ends in a 404 that explains nothing (#268).
pub(crate) fn no_desktop_build(lang: &str, platform: &str) -> Option<String> {
    if DESKTOP_PLATFORMS.contains(&platform) {
        return None;
    }
    let (arch, rest) = platform.split_once('-').unwrap_or((platform, ""));
    let os = if rest.ends_with("apple-darwin") {
        "macOS"
    } else if rest.ends_with("windows-msvc") {
        "Windows"
    } else {
        "Linux"
    };
    let mut args = atlas_i18n::Args::new();
    args.set("arch", arch);
    args.set("system", os);
    args.set("url", format!("https://github.com/{REPO}/releases"));
    Some(atlas_i18n::translate(
        lang,
        "desktop_cli_no_build",
        Some(&args),
    ))
}

// ── actions ───────────────────────────────────────────────────────────────────

fn status(installed: Option<&Path>) -> Result<()> {
    use atlas_look::{Mark, Out, tilde};
    let out = Out::stdout();
    match installed {
        None => match atlas_core::paths::packaged_app() {
            Some(pkg) => {
                let found = t!("cmd_desktop_status_packaged", path = tilde(&pkg));
                println!("{}", out.said(Mark::Done, &found));
            }
            None => {
                println!("{}", out.said(Mark::Off, &t!("cmd_desktop_status_missing")));
                println!("{}", out.next("atlas app", ""));
            }
        },
        Some(app) => {
            let version = app_version(app).unwrap_or_else(|| "?".into());
            let has = t!("cmd_desktop_status_version", version = version);
            println!("{}", out.said(Mark::Done, &out.strong(&has)));
            let path = t!("cmd_desktop_status_path", path = tilde(app));
            println!("    {}", out.dim(&path));
            if is_symlink(app) {
                let to = std::fs::read_link(app).unwrap_or_default();
                let linked = t!("cmd_desktop_status_linked", path = tilde(&to));
                println!("    {}", out.dim(&linked));
            }
        }
    }
    let cli = t!("cmd_desktop_status_cli", version = current_version());
    println!("    {}", out.dim(&cli));
    Ok(())
}

/// After `atlas update`: keep an installed (not linked) app in lockstep with the CLI.
async fn sync(installed: Option<&Path>) -> Result<()> {
    // The update that spawned this already holds the lock; a standalone `--sync` takes it.
    let _lock = if std::env::var_os(update_core::HOLDS_LOCK_ENV).is_some() {
        None
    } else {
        Some(update_core::UpdateLock::acquire()?)
    };
    sync_app(installed)
}

/// The one line `atlas update` prints when the app is a dev-build link it will not replace.
fn linked_notice(app: &Path) -> String {
    let path = atlas_look::tilde(app);
    let out = atlas_look::Out::stdout();
    format!(
        "  {}",
        out.dim(&t!("cmd_desktop_linked_notice", path = path))
    )
}

/// Bring the installed app to this CLI's version. Fails (instead of printing and moving on)
/// so `atlas update` can roll the CLI back and the app never ends up on another version.
pub(crate) fn sync_app(installed: Option<&Path>) -> Result<()> {
    sync_app_for(&current_platform(), installed)
}

/// [`sync_app`] on `platform`: where the release has no Atlas Desktop, an app that is installed anyway (built from
/// source, installed with `--from`) is left as it is and `atlas update` goes on, instead of failing on a download
/// that cannot exist and rolling the CLI back.
fn sync_app_for(platform: &str, installed: Option<&Path>) -> Result<()> {
    let Some(app) = installed else { return Ok(()) };
    if is_symlink(app) {
        println!("{}", linked_notice(app));
        return Ok(());
    }
    if no_desktop_build(atlas_i18n::lang(), platform).is_some() {
        let path = app.display().to_string();
        let note = atlas_i18n::t!("desktop_cli_left_alone", path = path, platform = platform);
        println!("  {}", atlas_look::Out::stdout().dim(&note));
        return Ok(());
    }
    let want = current_version();
    if app_version(app).as_deref() == Some(want) {
        return Ok(());
    }
    update_core::phase(update_core::Phase::UpdateApp);
    println!(
        "  {} {}",
        atlas_look::Out::stdout().mark(atlas_look::Mark::Live),
        t!("cmd_desktop_updating", version = want)
    );
    let (_dir, src) = download(want)?;
    install_app(&src, app, Some(want))?;
    println!(
        "  {} {}",
        atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
        t!("cmd_desktop_updated", version = want)
    );
    Ok(())
}

fn latest_release() -> Result<String> {
    Ok(
        atlas_core::github::latest_release(REPO, atlas_core::channel::current())?
            .version()
            .to_string(),
    )
}

/// Download the app tarball (+ checksum) of `version` into a temp dir and verify it.
/// The `TempDir` must outlive the install: dropping it deletes the tarball.
fn download(version: &str) -> Result<(tempfile::TempDir, PathBuf)> {
    let asset = asset_name(version);
    let dir = tempfile::Builder::new()
        .prefix(&format!("atlas-desktop-{version}-"))
        .tempdir()?;
    println!(
        "  {} {}",
        atlas_look::Out::stdout().mark(atlas_look::Mark::Live),
        t!("desktop_pkg_downloading", asset = asset.as_str())
    );
    let tarball = download_verified(
        &format!("v{version}"),
        &asset,
        dir.path(),
        update_core::bytes,
    )?;
    Ok((dir, tarball))
}

/// Install the downloaded (or `--from`) app at `target`; `version` when known.
fn install_app(source: &Path, target: &Path, version: Option<&str>) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = version; // the bundle's Info.plist carries it
        install(source, target)
    }
    #[cfg(target_os = "linux")]
    return super::desktop_linux::install(source, target, version);
    #[cfg(windows)]
    super::desktop_windows::install(source, target, version)
}

/// Put the bundle at `source` (`.app` dir or `.app.tar.gz`) at `target`, replacing any
/// existing app only once the new one is fully in place next to it. The old bundle is kept as
/// `.Atlas.app.old` until the new one is at `target`, so a crash between the two renames leaves
/// a bundle [`recover`] puts back, never no app at all. Staging dirs are removed on every path.
#[cfg(target_os = "macos")]
pub(crate) fn install(source: &Path, target: &Path) -> Result<()> {
    install_with(
        source,
        target,
        &applications_folders(),
        &atlas_core::launch_services::register,
    )
}

/// Where an installed app lives: the only places Launch Services is told about.
#[cfg(target_os = "macos")]
fn applications_folders() -> [PathBuf; 2] {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    [PathBuf::from("/Applications"), home.join("Applications")]
}

/// [`install`] with the applications folders and the Launch Services registrar given.
#[cfg(target_os = "macos")]
fn install_with(
    source: &Path,
    target: &Path,
    applications: &[PathBuf],
    register: &dyn Fn(&Path),
) -> Result<()> {
    let parent = target.parent().with_context(|| {
        t!(
            "cmd_desktop_bad_install_path",
            path = target.display().to_string()
        )
    })?;
    std::fs::create_dir_all(parent).with_context(|| {
        t!(
            "cmd_install_create_failed",
            path = parent.display().to_string()
        )
    })?;
    recover(target);
    let staging = Staging(parent.join(".Atlas.app.new"));
    let extract = Staging(parent.join(".Atlas.app.extract"));
    // Leftovers of a run that was killed before its guards could drop.
    let _ = remove(&staging.0);
    let _ = remove(&extract.0);

    let src_app = if source.is_dir() {
        source.to_path_buf()
    } else {
        std::fs::create_dir_all(&extract.0)?;
        run(Command::new("/usr/bin/tar")
            .arg("xzf")
            .arg(source)
            .arg("-C")
            .arg(&extract.0))?;
        let app = extract.0.join(APP);
        if !app.is_dir() {
            bail!(
                "{}",
                t!(
                    "cmd_desktop_no_app_in_source",
                    path = source.display().to_string(),
                    app = APP
                )
            );
        }
        app
    };
    // ditto keeps the bundle's symlinks, xattrs and code signature intact.
    run(Command::new("/usr/bin/ditto").arg(&src_app).arg(&staging.0))?;
    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&staging.0)
        .status();

    swap(&staging.0, target)?;
    // Refresh Launch Services so Spotlight/Dock pick up the new version.
    if applications.iter().any(|dir| dir == parent) {
        register(target);
    }
    Ok(())
}

/// Removes a staging path when dropped, so no error path leaves a half-copied bundle behind
/// (the disk-full case is exactly when a leftover hurts most).
#[cfg(target_os = "macos")]
struct Staging(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = remove(&self.0);
    }
}

/// The old bundle of an in-flight swap, beside `target`.
#[cfg(target_os = "macos")]
fn old_path(target: &Path) -> PathBuf {
    target.with_file_name(".Atlas.app.old")
}

/// Replace `target` by the finished bundle `staging` (same folder): the old one moves to
/// `.Atlas.app.old`, the new one takes its place, and only then is the old one deleted. When the
/// second rename fails the old bundle goes back.
#[cfg(target_os = "macos")]
fn swap(staging: &Path, target: &Path) -> Result<()> {
    let old = old_path(target);
    let _ = remove(&old);
    let had_old = target.symlink_metadata().is_ok();
    if had_old {
        std::fs::rename(target, &old).with_context(|| {
            t!(
                "cmd_desktop_move_failed",
                path = target.display().to_string()
            )
        })?;
    }
    if let Err(e) = std::fs::rename(staging, target) {
        if had_old {
            let _ = std::fs::rename(&old, target);
        }
        return Err(e).with_context(|| {
            t!(
                "cmd_desktop_install_failed",
                path = target.display().to_string()
            )
        });
    }
    let _ = remove(&old);
    Ok(())
}

/// Undo a swap that was killed between its two renames: `target` is gone but `.Atlas.app.old`
/// is the app it replaced, so put it back. When both exist the swap finished and `old` is only
/// garbage. Returns true when the old app was restored.
#[cfg(target_os = "macos")]
pub(crate) fn recover(target: &Path) -> bool {
    let old = old_path(target);
    if old.symlink_metadata().is_err() {
        return false;
    }
    if target.symlink_metadata().is_ok() {
        let _ = remove(&old);
        return false;
    }
    std::fs::rename(&old, target).is_ok()
}

/// [`recover`] for every place an app can live, before anything looks for the installed one.
#[cfg(target_os = "macos")]
fn recover_interrupted_swap() {
    for dir in applications_folders() {
        if recover(&dir.join(APP)) {
            eprintln!(
                "  {} {}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Needs),
                t!(
                    "cmd_desktop_restored",
                    path = dir.join(APP).display().to_string()
                )
            );
        }
    }
}

#[cfg(target_os = "macos")]
fn remove(p: &Path) -> std::io::Result<()> {
    if is_symlink(p) || p.is_file() {
        std::fs::remove_file(p)
    } else {
        std::fs::remove_dir_all(p)
    }
}

#[cfg(target_os = "macos")]
fn run(cmd: &mut Command) -> Result<()> {
    let out = cmd
        .output()
        .with_context(|| t!("cmd_desktop_run_failed", command = format!("{cmd:?}")))?;
    if !out.status.success() {
        bail!(
            "{}",
            t!(
                "cmd_desktop_command_failed",
                command = format!("{cmd:?}"),
                reason = String::from_utf8_lossy(&out.stderr).trim().to_string()
            )
        );
    }
    Ok(())
}

/// The app is the person's, whoever asked for it to be opened: the marks of an agent that runs this command stay out of
/// it (macOS hands `open`'s environment to the app), or the app takes its own person for that agent and refuses him.
/// An instance an agent started for itself keeps them: nothing in it is the person's.
pub(super) fn leave_agent_marks<'a>(cmd: &'a mut Command, home: &Path) -> &'a mut Command {
    if !atlas_core::agents::agent_instance_home(home) {
        for marker in atlas_core::agents::agent_markers() {
            cmd.env_remove(marker);
        }
    }
    cmd
}

/// Launch the app. `args` (a path to open) go to its argv; `open --args` only reaches a fresh
/// launch on macOS, which is why `atlas <path>` asks a running app through its control socket.
#[cfg(target_os = "macos")]
pub(crate) fn open(app: &Path, args: &[std::ffi::OsString]) -> Result<()> {
    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg(app);
    if !args.is_empty() {
        cmd.arg("--args").args(args);
    }
    run(leave_agent_marks(&mut cmd, &atlas_core::paths::home_dir()))
}

#[cfg(target_os = "linux")]
pub(crate) fn open(app: &Path, args: &[std::ffi::OsString]) -> Result<()> {
    super::desktop_linux::open(app, args)
}

#[cfg(windows)]
pub(crate) fn open(app: &Path, args: &[std::ffi::OsString]) -> Result<()> {
    super::desktop_windows::open(app, args)
}

/// `bun run desktop:dev` from the atlas workspace (hot-reloading frontend + Tauri shell).
/// Agent instances keep their window outside every macOS display; there is no equivalent here.
#[cfg(windows)]
fn agent(_stop: bool, _gc: bool, _name: Option<String>, _scratch: bool) -> Result<()> {
    bail!("{}", t!("cmd_desktop_agent_not_on_windows"))
}

#[cfg(windows)]
fn restart_agent(_name: &str) -> Result<()> {
    bail!("{}", t!("cmd_desktop_agent_not_on_windows"))
}

#[cfg(unix)]
fn restart_agent(name: &str) -> Result<()> {
    super::desktop_agent::restart(name)
}

/// `atlas app --agent [--name N] [--scratch] [--stop]`: see `desktop_agent.rs`.
#[cfg(unix)]
fn agent(stop: bool, gc: bool, name: Option<String>, scratch: bool) -> Result<()> {
    if gc {
        return super::desktop_agent::gc();
    }
    if stop {
        return super::desktop_agent::stop(name.as_deref());
    }
    let exe = std::env::current_exe()?;
    // The CLI built from a checkout knows its repo; otherwise the checkout we are standing in.
    let repo = match super::desktop_agent::repo_of_exe(&exe) {
        Some(r) => r,
        None => super::link::find_workspace_root()?,
    };
    super::desktop_agent::start(super::desktop_agent::StartOpts {
        name,
        scratch,
        atlas_bin: exe,
        repo,
        extra_env: vec![],
    })
}

fn dev() -> Result<()> {
    let ws = super::link::find_workspace_root()?;
    if !ws.join("apps/desktop/package.json").is_file() {
        bail!(
            "{}",
            t!(
                "cmd_desktop_not_atlas_repo",
                path = ws.display().to_string()
            )
        );
    }
    let st = Command::new("bun")
        .args(["run", "desktop:dev"])
        .current_dir(&ws)
        .status()
        .with_context(|| t!("cmd_desktop_no_bun"))?;
    if !st.success() {
        bail!(
            "{}",
            t!(
                "cmd_desktop_dev_exited",
                status = atlas_i18n::chrome::exit_text(st)
            )
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real app, 2026-12-30: an app opened by an agent (`atlas app`, `atlas update`) carried the agent's marks and
    /// refused its own person a code for this computer.
    #[cfg(unix)]
    #[test]
    fn an_app_an_agent_opens_does_not_take_its_person_for_the_agent() {
        let seen = |home: &str| {
            let mut cmd = Command::new("/usr/bin/env");
            for marker in atlas_core::agents::agent_markers() {
                cmd.env(marker, "1");
            }
            leave_agent_marks(&mut cmd, Path::new(home));
            let out = String::from_utf8(cmd.output().unwrap().stdout).unwrap();
            atlas_core::agents::inside_agent(|k| {
                out.lines()
                    .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
                    .map(str::to_string)
            })
        };
        assert!(!seen("/Users/m"));
        assert!(
            seen("/tmp/atlas-agent-x/home"),
            "an agent's own instance stays one"
        );
    }

    /// A linked app is never replaced by an update: `sync_app` succeeds, the link and what it
    /// points at stay, and the notice names the app and the way out in one line.
    #[cfg(unix)]
    #[test]
    fn sync_leaves_a_linked_app_alone_and_says_so() {
        let tmp = tempfile::tempdir().unwrap();
        let dev = tmp.path().join("dev-build");
        std::fs::write(&dev, "dev").unwrap();
        let app = tmp.path().join("atlas-app");
        std::os::unix::fs::symlink(&dev, &app).unwrap();

        sync_app(Some(&app)).unwrap();

        assert_eq!(std::fs::read_link(&app).unwrap(), dev);
        assert_eq!(std::fs::read_to_string(&dev).unwrap(), "dev");
        let line = linked_notice(&app);
        assert!(line.contains(&app.display().to_string()), "{line}");
        assert!(
            line.contains("left alone") && line.contains("atlas unlink"),
            "{line}"
        );
        assert_eq!(line.lines().count(), 1);
    }

    /// The asset the release workflow uploads per platform (`release.yml`, `generate-manifest.py`).
    #[test]
    fn the_app_asset_is_the_platforms_bundle() {
        let name = asset_name("1.6.0");
        if cfg!(target_os = "macos") {
            assert_eq!(
                name,
                format!("Atlas-1.6.0-{}.app.tar.gz", current_platform())
            );
        } else if cfg!(windows) {
            assert_eq!(name, "Atlas-1.6.0-x86_64-pc-windows-msvc-setup.exe");
        } else {
            assert_eq!(name, format!("Atlas-1.6.0-{}.AppImage", current_platform()));
        }
    }

    // #268: `atlas app` on arm64 Linux asked for `Atlas-<v>-aarch64-unknown-linux-gnu.AppImage`, which release.yml
    // never builds, and printed a download error.
    #[test]
    fn a_platform_the_release_has_no_desktop_for_says_so_instead_of_a_404() {
        let why = no_desktop_build("en", "aarch64-unknown-linux-gnu")
            .expect("no desktop build for arm64 Linux");
        assert!(why.contains("not published for aarch64 Linux"), "{why}");
        assert!(why.contains("CLI"), "says what is published: {why}");
        assert!(
            why.contains(&format!("https://github.com/{REPO}/releases")),
            "links the release: {why}"
        );
        assert!(
            why.contains("--from"),
            "says how to use a build of one's own: {why}"
        );
        // Arm Windows and Intel macOS are not built either.
        assert!(
            no_desktop_build("en", "aarch64-pc-windows-msvc")
                .unwrap()
                .contains("aarch64 Windows")
        );
        assert!(
            no_desktop_build("en", "x86_64-apple-darwin")
                .unwrap()
                .contains("x86_64 macOS")
        );
    }

    #[test]
    fn every_platform_the_release_builds_has_a_desktop_download() {
        for p in DESKTOP_PLATFORMS {
            assert_eq!(no_desktop_build("en", p), None, "{p}");
        }
    }

    /// An app installed by hand on a platform without a release build does not fail `atlas update`.
    #[cfg(unix)]
    #[test]
    fn sync_skips_an_app_the_release_cannot_update_instead_of_downloading() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("atlas-desktop");
        std::fs::write(&app, "my own build").unwrap();
        // No network and no stub curl here: an attempted download would be an error.
        sync_app_for("aarch64-unknown-linux-gnu", Some(&app)).unwrap();
        assert_eq!(std::fs::read_to_string(&app).unwrap(), "my own build");
    }

    /// A minimal bundle: enough for `install` and `app_version`.
    #[cfg(target_os = "macos")]
    fn fake_app(dir: &Path, version: &str) -> PathBuf {
        let app = dir.join(APP);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"#
            ),
        )
        .unwrap();
        app
    }

    // Uses `ditto`, which only exists on macOS (Atlas Desktop is macOS-only).
    #[cfg(target_os = "macos")]
    #[test]
    fn install_from_tarball_then_replace_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fake_app(&src, "1.0.0");
        let tarball = tmp.path().join("a.app.tar.gz");
        run(Command::new("/usr/bin/tar")
            .arg("czf")
            .arg(&tarball)
            .arg("-C")
            .arg(&src)
            .arg(APP))
        .unwrap();

        let target = tmp.path().join("Applications").join(APP);
        let registered = std::cell::RefCell::new(Vec::new());
        let register = |app: &Path| registered.borrow_mut().push(app.to_path_buf());
        // A temp folder that is no applications folder: the developer's Launch Services is told nothing.
        let real = [tmp.path().join("real")];
        install_with(&tarball, &target, &real, &register).unwrap();
        assert_eq!(*registered.borrow(), Vec::<PathBuf>::new());
        assert_eq!(app_version(&target).as_deref(), Some("1.0.0"));

        let src2 = tmp.path().join("src2");
        let newer = fake_app(&src2, "1.1.0");
        install_with(&newer, &target, &real, &register).unwrap();
        assert_eq!(app_version(&target).as_deref(), Some("1.1.0"));
        // The same target as an applications folder: one call, for it.
        let installed = real[0].join(APP);
        install_with(&newer, &installed, &real, &register).unwrap();
        assert_eq!(*registered.borrow(), [installed]);
        let leftovers: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec![APP.to_string()]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn install_rejects_tarball_without_app() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("x"), "x").unwrap();
        let tarball = tmp.path().join("bad.tar.gz");
        run(Command::new("/usr/bin/tar")
            .arg("czf")
            .arg(&tarball)
            .arg("-C")
            .arg(tmp.path())
            .arg("x"))
        .unwrap();
        let target = tmp.path().join("Apps").join(APP);
        let register = |app: &Path| panic!("registered {}", app.display());
        let apps = [tmp.path().join("Apps")];
        assert!(install_with(&tarball, &target, &apps, &register).is_err());
        assert!(target.symlink_metadata().is_err());
        let left: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .map(|d| d.map(|e| e.unwrap().file_name()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{left:?}");
    }

    #[cfg(target_os = "macos")]
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// A kill between `target → .Atlas.app.old` and `staging → target` leaves no `Atlas.app`.
    /// The next sync/install must put the old app back instead of reporting "not installed".
    #[cfg(target_os = "macos")]
    #[test]
    fn a_swap_killed_between_its_renames_is_recovered() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join(APP);
        let old = fake_app(&tmp.path().join("prev"), "1.0.0");
        std::fs::rename(&old, old_path(&target)).unwrap();
        assert!(target.symlink_metadata().is_err());

        assert!(recover(&target));
        assert_eq!(app_version(&target).as_deref(), Some("1.0.0"));
        assert!(old_path(&target).symlink_metadata().is_err());
        // Nothing left to recover the second time.
        assert!(!recover(&target));
    }

    /// The swap finished but the process died before deleting `old`: the new app stays, `old` goes.
    #[cfg(target_os = "macos")]
    #[test]
    fn recovery_never_replaces_a_finished_install_with_its_leftover() {
        let tmp = tempfile::tempdir().unwrap();
        let target = fake_app(tmp.path(), "2.0.0");
        let stale = fake_app(&tmp.path().join("prev"), "1.0.0");
        std::fs::rename(&stale, old_path(&target)).unwrap();

        assert!(!recover(&target));
        assert_eq!(app_version(&target).as_deref(), Some("2.0.0"));
        assert_eq!(names(tmp.path()), ["Atlas.app", "prev"]);
    }

    /// `install` itself heals a previous crash first, so the update that follows starts from the
    /// old app and ends on the new one with nothing else on disk.
    #[cfg(target_os = "macos")]
    #[test]
    fn install_after_a_crashed_swap_ends_on_the_new_version_with_no_leftovers() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("Applications");
        std::fs::create_dir_all(&apps).unwrap();
        let target = apps.join(APP);
        let prev = fake_app(&tmp.path().join("prev"), "1.0.0");
        std::fs::rename(&prev, old_path(&target)).unwrap();
        let newer = fake_app(&tmp.path().join("new"), "1.1.0");

        install_with(&newer, &target, &[], &|_| {}).unwrap();

        assert_eq!(app_version(&target).as_deref(), Some("1.1.0"));
        assert_eq!(names(&apps), [APP]);
    }

    /// The old app is still where it was while the new one is not yet in place, and comes back
    /// when the second rename fails.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_failed_swap_keeps_the_old_app() {
        let tmp = tempfile::tempdir().unwrap();
        let target = fake_app(tmp.path(), "1.0.0");
        // The staging bundle does not exist, so the second rename fails.
        let missing = tmp.path().join(".Atlas.app.new");
        assert!(swap(&missing, &target).is_err());
        assert_eq!(app_version(&target).as_deref(), Some("1.0.0"));
        assert!(old_path(&target).symlink_metadata().is_err());
    }

    /// A download that is not a tarball fails `tar` after the extract dir was created: the error
    /// path must not leave the extract dir (or a staging bundle) behind, and the installed app stays.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_failure_after_staging_leaves_no_leftovers_and_keeps_the_old_app() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("Applications");
        let target = fake_app(&apps, "1.0.0");
        let corrupt = tmp.path().join("Atlas.app.tar.gz");
        std::fs::write(&corrupt, b"not a tarball").unwrap();

        assert!(install(&corrupt, &target).is_err());
        assert_eq!(app_version(&target).as_deref(), Some("1.0.0"));
        assert_eq!(names(&apps), [APP]);
    }
}
