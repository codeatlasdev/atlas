//! Versions, dev links and self-update. All installs go through the CLI
//! (`atlas update` → `atlas desktop --sync`), so the app and the terminal share
//! one code path for downloading, verifying and replacing binaries.

use atlas_core::sys::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::channel::{self, Action, Channel};
use atlas_core::github::GithubError;
use atlas_i18n::t;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::cmds::atlas_bin;

const REPO: &str = "codeatlasdev/atlas";

/// Version this app reports as installed. Debug builds honour `ATLAS_DEBUG_FAKE_VERSION`
/// so the "behind" UI can be exercised without a real older build.
fn app_version() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("ATLAS_DEBUG_FAKE_VERSION")
        && semver::Version::parse(&v).is_ok()
    {
        return v;
    }
    env!("CARGO_PKG_VERSION").to_string()
}

/// An install is running in this process (any window, the tray): a second one is refused.
static INSTALLING: AtomicBool = AtomicBool::new(false);

struct InstallGuard;

impl InstallGuard {
    fn take() -> Result<Self, String> {
        INSTALLING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| t!("native_updates_already_running"))
    }
}

impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::Release);
    }
}

/// Structured progress of an install, parsed from the CLI's `@@atlas …` lines and sent as
/// `updates://progress`. The phase ids match `Phase::id` in `atlas-cli`'s `update_core`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Progress {
    Phase {
        id: String,
    },
    Bytes {
        done: u64,
        total: u64,
    },
    Rollback {
        state: String,
    },
    Host {
        state: String,
        live: u64,
    },
    /// Nothing was installed: Homebrew or a system package manager owns this Atlas.
    /// `how` is `homebrew` or `package`. For a package, `manager` (`apt`, `dnf`, `pacman`,
    /// `zypper`) and `command` (what the user runs) say how to update it, and `installable`
    /// that running `atlas update --yes` (after the app's own confirmation) would do it.
    Managed {
        how: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        manager: Option<String>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        installable: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        command: Option<String>,
    },
}

/// `@@atlas phase download` / `@@atlas bytes 10 100` / `@@atlas rollback restored` /
/// `@@atlas managed homebrew` / `@@atlas managed package apt install sudo apt install ./x.deb`.
fn parse_progress(line: &str) -> Option<Progress> {
    let mut it = line.strip_prefix("@@atlas ")?.split_whitespace();
    match it.next()? {
        "phase" => Some(Progress::Phase {
            id: it.next()?.to_string(),
        }),
        "bytes" => Some(Progress::Bytes {
            done: it.next()?.parse().ok()?,
            total: it.next()?.parse().ok()?,
        }),
        "rollback" => Some(Progress::Rollback {
            state: it.next()?.to_string(),
        }),
        "host" => Some(Progress::Host {
            state: it.next()?.to_string(),
            live: it.next().and_then(|n| n.parse().ok()).unwrap_or(0),
        }),
        "managed" => {
            let how = it.next()?.to_string();
            let manager = it.next().map(String::from);
            let installable = it.next() == Some("install");
            let command = it.collect::<Vec<_>>().join(" ");
            Some(Progress::Managed {
                how,
                manager,
                installable,
                command: (!command.is_empty()).then_some(command),
            })
        }
        _ => None,
    }
}

#[derive(Serialize)]
pub struct CliInfo {
    path: Option<String>,
    version: Option<String>,
    /// `atlas link`: `~/.atlas/bin/atlas` → the repo's `target/debug/atlas`.
    linked_to: Option<String>,
    error: Option<String>,
    /// Installed at `~/.atlas/bin`, but the login shell's `PATH` has no `atlas`: offer `cli_add_to_path`.
    needs_path: bool,
}

#[derive(Serialize)]
pub struct AppInfo {
    version: String,
    /// The `.app` this process runs from (None when running `cargo tauri dev`).
    bundle: Option<String>,
    /// The installed `Atlas.app` is a symlink to a dev bundle (`atlas link --desktop`).
    linked_to: Option<String>,
    dev: bool,
}

#[derive(Serialize)]
pub struct SystemInfo {
    app: AppInfo,
    cli: CliInfo,
}

#[derive(Serialize)]
pub struct Release {
    version: String,
    url: String,
    published_at: String,
    notes: String,
    /// The channel this release was cut for (`stable`/`beta`/`alpha`; `stable` for a label
    /// Atlas does not ship, which no channel offers anyway).
    channel: String,
    /// What installing `version` is for this app: `update`, `downgrade` or `none`.
    action: Action,
    /// `action == downgrade`: the offer is older than what runs (never installed on its own).
    downgrade: bool,
    /// Installed CLI is older than `version` (false when unknown, unparseable or not older).
    cli_behind: bool,
    /// This app is older than `version`.
    app_behind: bool,
    /// Installed CLI is newer than `version`.
    cli_ahead: bool,
    /// This app is newer than `version`.
    app_ahead: bool,
    /// The version this app runs was withdrawn (`data/yanked.json`): why, and what replaces it.
    /// `null` when it was not (or the list could not be read).
    yanked: Option<atlas_core::yanked::Yank>,
}

/// What `offered` is relative to `installed`; unknown or unparseable → `None`.
fn action_of(offered: &str, installed: Option<&str>) -> Action {
    let (Some(o), Some(i)) = (
        channel::parse_tag(offered),
        installed.and_then(channel::parse_tag),
    ) else {
        return Action::None;
    };
    match channel::decide(&i, &o) {
        channel::Decision::Upgrade => Action::Update,
        channel::Decision::Ahead => Action::Downgrade,
        channel::Decision::Current => Action::None,
    }
}

/// `behind`/`ahead` flags of one component (only an upgrade is "behind").
struct Flavor {
    behind: bool,
    ahead: bool,
}

impl Flavor {
    fn of(a: Action) -> Self {
        Self {
            behind: a == Action::Update,
            ahead: a == Action::Downgrade,
        }
    }
}

impl Release {
    /// `info` as the app sees it given the installed CLI (when known) and app versions.
    fn new(
        info: atlas_core::github::ReleaseInfo,
        cli: Option<&str>,
        app: &str,
        yanked: Option<atlas_core::yanked::Yank>,
    ) -> Self {
        let version = info.version().to_string();
        let (cli_f, app_f) = (
            Flavor::of(action_of(&version, cli)),
            Flavor::of(action_of(&version, Some(app))),
        );
        let action = action_of(&version, Some(app));
        Self {
            channel: channel::parse_tag(&version)
                .and_then(|v| Channel::of_version(&v))
                .unwrap_or_default()
                .to_string(),
            downgrade: action == Action::Downgrade,
            action,
            cli_behind: cli_f.behind,
            cli_ahead: cli_f.ahead,
            app_behind: app_f.behind,
            app_ahead: app_f.ahead,
            yanked,
            notes: info.notes().to_string(),
            url: info.url,
            published_at: info.published_at,
            version,
        }
    }
}

/// First line of `atlas version` is `atlas X.Y.Z`.
pub(crate) async fn cli_version(bin: &Path) -> Option<String> {
    let out = tokio::process::Command::new(bin)
        .no_window()
        .arg("version")
        .output()
        .await
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("atlas "))
        .map(|v| v.trim().to_string())
}

fn link_target(p: &Path) -> Option<String> {
    std::fs::read_link(p)
        .ok()
        .map(|t| t.to_string_lossy().into_owned())
}

/// Linux: the AppImage this process runs from (`$APPIMAGE`, set by its runtime), else the distro
/// package's `/usr/bin/atlas-desktop`. Windows: the installer's exe
/// ([`atlas_core::paths::installed_app`], `%LOCALAPPDATA%\Atlas\atlas-desktop.exe`) when this
/// process is it. None for a dev build, which then shows the dev line and pauses updates.
#[cfg(not(target_os = "macos"))]
fn own_bundle() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("APPIMAGE").map(PathBuf::from)
        && p.is_absolute()
    {
        return Some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let packaged = if cfg!(windows) {
        atlas_core::paths::installed_app()
    } else {
        atlas_core::paths::packaged_app()
    };
    packaged.is_some_and(|p| same_file(&p, &exe)).then_some(exe)
}

/// Same file on disk; Windows paths differ in case and `\\?\` prefixes, so compare canonical forms.
#[cfg(not(target_os = "macos"))]
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// `.../Atlas.app` when this binary is `.../Atlas.app/Contents/MacOS/<bin>`.
#[cfg(target_os = "macos")]
fn own_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

#[tauri::command]
pub async fn system_info() -> Result<SystemInfo, String> {
    let cli = match atlas_bin() {
        Err(e) => CliInfo {
            path: None,
            version: None,
            linked_to: None,
            error: Some(e),
            needs_path: false,
        },
        Ok(bin) => {
            let version = cli_version(&bin).await;
            // Windows: the installer's hook already added it, and this process cannot see a new registry PATH.
            let needs_path = !cfg!(windows)
                && bin.starts_with(atlas_core::paths::atlas_home())
                && tauri::async_runtime::spawn_blocking(|| {
                    let path = atlas_core::login_env::path_var();
                    atlas_core::paths::installed_cli_in(&path).is_none()
                })
                .await
                .unwrap_or(false);
            CliInfo {
                needs_path,
                linked_to: link_target(&bin),
                path: Some(bin.to_string_lossy().into_owned()),
                error: version
                    .is_none()
                    .then(|| t!("native_updates_cli_version_unreadable")),
                version,
            }
        }
    };
    let bundle = own_bundle();
    let app = AppInfo {
        version: app_version(),
        dev: bundle.is_none(),
        bundle: bundle.map(|b| b.to_string_lossy().into_owned()),
        linked_to: atlas_core::paths::installed_app()
            .as_deref()
            .and_then(link_target),
    };
    Ok(SystemInfo { app, cli })
}

/// The person asked for `atlas` in their own terminals: `atlas install` with the installed CLI (PATH lines
/// and skills, as install.sh does), then probe the login shell again so `system_info` sees the new `PATH`.
#[tauri::command]
pub async fn cli_add_to_path(app: AppHandle) -> Result<(), String> {
    stream(&app, &["install"]).await?;
    tauri::async_runtime::spawn_blocking(atlas_core::login_env::reprobe)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

type Newest = (
    atlas_core::github::ReleaseInfo,
    Option<atlas_core::yanked::Yank>,
);

/// Debug only (`ATLAS_DEBUG_FIXED_UPDATES`, set by the menu sweep for its instance): the update check answers "this
/// version is the newest" from here, so what is on Settings ▸ General never depends on GitHub (slow, or refusing a
/// runner, it left "Release on GitHub" out and "Check now" disabled).
fn fixed_updates() -> bool {
    cfg!(debug_assertions) && std::env::var_os("ATLAS_DEBUG_FIXED_UPDATES").is_some()
}

/// The newest release and whether this app's was withdrawn: what `github` answers, or `app` itself when `fixed`.
fn newest(
    fixed: bool,
    app: &str,
    github: impl FnOnce() -> Result<Newest, GithubError>,
) -> Result<Newest, GithubError> {
    if !fixed {
        return github();
    }
    let info = atlas_core::github::ReleaseInfo {
        tag_name: format!("v{app}"),
        url: format!("https://github.com/{REPO}/releases/tag/v{app}"),
        published_at: String::new(),
        body: String::new(),
    };
    Ok((info, None))
}

/// Latest published release (public GitHub Releases API).
#[tauri::command]
pub async fn latest_release() -> Result<Release, String> {
    let app = app_version();
    let (info, yanked) = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        move || {
            newest(fixed_updates(), &app, || {
                let info = atlas_core::github::latest_release(REPO, channel::current())?;
                Ok((info, atlas_core::github::yank_of(REPO, &app)))
            })
        }
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| atlas_i18n::github_error(&e))?;
    let cli = match atlas_bin() {
        Ok(bin) => cli_version(&bin).await,
        Err(_) => None,
    };
    Ok(Release::new(info, cli.as_deref(), &app, yanked))
}

/// Platform suffix of the release assets (`aarch64-apple-darwin`, ...), as `atlas update` names them.
fn platform() -> String {
    let arch = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    format!("{arch}-apple-darwin")
}

/// Bytes an update to `version` downloads (CLI tarball + app tarball, whichever is behind);
/// `None` when a size cannot be read (offline, asset missing).
#[tauri::command]
pub async fn update_size(version: String, cli: bool, app: bool) -> Option<u64> {
    tauri::async_runtime::spawn_blocking(move || {
        let tag = format!("v{version}");
        let p = platform();
        let mut total = 0;
        if cli {
            total +=
                atlas_core::github::asset_size(REPO, &tag, &format!("atlas-{version}-{p}.tar.gz"))?;
        }
        if app {
            total += atlas_core::github::asset_size(
                REPO,
                &tag,
                &format!("Atlas-{version}-{p}.app.tar.gz"),
            )?;
        }
        (total > 0).then_some(total)
    })
    .await
    .ok()
    .flatten()
}

/// One published release, for the "What's new" sheet.
#[derive(Serialize)]
pub struct ReleaseNotes {
    version: String,
    url: String,
    published_at: String,
    notes: String,
}

/// Release notes of every release in `(from, to]`, newest first (at most 10).
#[tauri::command]
pub async fn releases_between(from: String, to: String) -> Result<Vec<ReleaseNotes>, String> {
    const MAX: usize = 10;
    if fixed_updates() {
        return Ok(Vec::new());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let all = atlas_core::github::releases_up_to(REPO, channel::current(), &to)
            .map_err(|e| atlas_i18n::github_error(&e))?;
        Ok(atlas_core::github::in_range(all, &from, &to)
            .into_iter()
            .take(MAX)
            .map(|info| ReleaseNotes {
                version: info.version().to_string(),
                notes: info.notes().to_string(),
                url: info.url,
                published_at: info.published_at,
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// How long the last lines of a command that ended may take to arrive.
const LAST_LINES: std::time::Duration = std::time::Duration::from_secs(2);

async fn pump<R: tokio::io::AsyncRead + Unpin>(rd: R, mut line: impl FnMut(String)) {
    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        line(atlas_tui::runtime::text::strip_ansi(&l));
    }
}

/// Hand each output line of `child` to `heard` until it EXITS; how it ended, and the last thing it said on stderr (the
/// error, on failure) as `heard` returned it. Not until its output ends: what it leaves running (the terminal host that
/// an update starts) may hold the pipes for as long as it lives (#1590).
async fn until_exit(
    child: &mut tokio::process::Child,
    heard: impl Fn(String) -> Option<String>,
) -> std::io::Result<(std::process::ExitStatus, String)> {
    let out = child.stdout.take().expect("piped");
    let err = child.stderr.take().expect("piped");
    let last = parking_lot::Mutex::new(String::new());
    let read = async {
        tokio::join!(
            pump(out, |l| drop(heard(l))),
            pump(err, |l| {
                if let Some(said) = heard(l) {
                    *last.lock() = said;
                }
            })
        )
    };
    tokio::pin!(read);
    let status = tokio::select! {
        status = child.wait() => {
            let _ = tokio::time::timeout(LAST_LINES, read.as_mut()).await;
            status?
        }
        _ = read.as_mut() => child.wait().await?,
    };
    let last = last.lock().clone();
    Ok((status, last))
}

/// Run an atlas CLI subcommand, streaming each output line as `updates://log`.
/// Only one install runs at a time in this process; the CLI's own lock covers other processes.
async fn stream(app: &AppHandle, args: &[&str]) -> Result<(), String> {
    let _guard = InstallGuard::take()?;
    let mut child = tokio::process::Command::new(atlas_bin()?)
        .no_window()
        .envs(crate::shell_env::vars_async().await)
        .args(args)
        .env("NO_COLOR", "1")
        .env("ATLAS_UPDATE_PROGRESS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| t!("native_updates_cannot_run_atlas", error = e.to_string()))?;
    let (st, last_err) = until_exit(&mut child, |line| {
        if let Some(p) = parse_progress(&line) {
            let _ = app.emit("updates://progress", p);
            return None;
        }
        let _ = app.emit("updates://log", &line);
        (!line.trim().is_empty()).then_some(line)
    })
    .await
    .map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err(if last_err.is_empty() {
            t!(
                "native_updates_install_failed",
                args = args.join(" "),
                status = st.to_string()
            )
        } else {
            last_err
        })
    }
}

/// Modification time of this bundle's `Info.plist`: changes when the app was replaced.
fn bundle_stamp() -> Option<std::time::SystemTime> {
    // Linux: the AppImage is one file, replaced by rename on update.
    let stamp = if cfg!(target_os = "macos") {
        own_bundle()?.join("Contents/Info.plist")
    } else {
        own_bundle()?
    };
    std::fs::metadata(stamp).ok()?.modified().ok()
}

/// Every channel with the copy and what it offers this app right now (network; an offline
/// check still returns the three cards, with empty offers).
#[tauri::command]
pub async fn update_channels() -> Result<Vec<channel::ChannelView>, String> {
    if fixed_updates() {
        return Ok(update_channels_offline());
    }
    let installed = semver::Version::parse(&app_version()).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        atlas_core::github::channel_views(REPO, &installed, channel::current())
    })
    .await
    .map_err(|e| e.to_string())
}

/// The three cards from copy alone (no network): what the UI shows while the live offers cannot
/// be read. Nothing is offered, so every action is `none`.
#[tauri::command]
pub fn update_channels_offline() -> Vec<channel::ChannelView> {
    let selected = channel::current();
    Channel::ALL
        .into_iter()
        .map(|c| channel::view(c, selected, &semver::Version::new(0, 0, 0), None))
        .collect()
}

/// The followed channel, the product stage and whether `ATLAS_UPDATE_CHANNEL` forces it.
#[derive(Serialize)]
pub struct ChannelState {
    channel: Channel,
    stage: String,
    stage_note: String,
    env_override: bool,
}

/// `override_` is the value of `ATLAS_UPDATE_CHANNEL`; an invalid one is ignored (as in atlas-core).
fn channel_state_at(file: &Path, override_: Option<&str>) -> ChannelState {
    ChannelState {
        channel: channel::effective(override_, channel::read_from(file)),
        stage: channel::stage().to_string(),
        stage_note: channel::stage_note().to_string(),
        env_override: override_.is_some_and(|s| s.parse::<Channel>().is_ok()),
    }
}

fn env_channel() -> Option<String> {
    std::env::var(channel::ENV).ok()
}

#[tauri::command]
pub fn update_channel_get() -> ChannelState {
    channel_state_at(&channel::file(), env_channel().as_deref())
}

/// Validate `name`, refuse under an active env override, persist into `file`.
fn set_channel_at(file: &Path, name: &str, override_: Option<&str>) -> Result<Channel, String> {
    let wanted: Channel = name.parse()?;
    if override_.is_some_and(|s| s.parse::<Channel>().is_ok()) {
        return Err(t!("native_updates_channel_forced", name = channel::ENV));
    }
    channel::write_to(file, wanted)
        .map_err(|e| t!("native_updates_channel_save_failed", error = e.to_string()))?;
    Ok(wanted)
}

/// Persist the channel in the file the CLI shares (`~/.atlas/update-channel`).
#[tauri::command]
pub fn update_channel_set(channel: String) -> Result<ChannelState, String> {
    let file = channel::file();
    let over = env_channel();
    set_channel_at(&file, &channel, over.as_deref())?;
    Ok(channel_state_at(&file, over.as_deref()))
}

#[cfg(test)]
fn release_sample(
    version: &str,
    cli: Option<&str>,
    app: &str,
    yanked: Option<atlas_core::yanked::Yank>,
) -> Release {
    let info = atlas_core::github::ReleaseInfo {
        tag_name: format!("v{version}"),
        url: format!("https://github.com/codeatlasdev/atlas/releases/tag/v{version}"),
        published_at: "2026-10-12".into(),
        body: "### Added\n- A thing".into(),
    };
    Release::new(info, cli, app, yanked)
}

/// Deterministic sample of everything the channel UI deserializes, for the frontend contract
/// test (`__fixtures__/channel-views.json`): produced by the real serializers.
#[cfg(test)]
fn fixture_views() -> serde_json::Value {
    let installed = semver::Version::parse("1.3.0").unwrap();
    let tag = |c: Channel| match c {
        Channel::Stable => Some("v1.3.0".to_string()),
        Channel::Beta => Some("v1.4.0-beta.2".to_string()),
        Channel::Alpha => Some("v1.4.0-alpha.3".to_string()),
    };
    let views = |sel: Channel, inst: &semver::Version| -> Vec<_> {
        Channel::ALL
            .into_iter()
            .map(|c| channel::view(c, sel, inst, tag(c)))
            .collect()
    };
    let older = semver::Version::parse("1.5.0").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("update-channel");
    channel::write_to(&file, Channel::Beta).unwrap();
    serde_json::json!({
        "installed": "1.3.0",
        "views": views(Channel::Stable, &installed),
        "ahead": views(Channel::Stable, &older),
        "offline": Channel::ALL
            .into_iter()
            .map(|c| channel::view(c, Channel::Beta, &installed, None))
            .collect::<Vec<_>>(),
        "release": {
            "update": release_sample("1.4.0-beta.2", Some("1.3.0"), "1.3.0", None),
            "downgrade": release_sample("1.3.0", Some("1.4.0"), "1.4.0", None),
            "none": release_sample("1.3.0", None, "1.3.0", None),
            // The app runs 1.4.0-beta.1, withdrawn; the channel's newest safe release is 1.4.0-beta.2.
            "yanked": release_sample("1.4.0-beta.2", Some("1.4.0-beta.1"), "1.4.0-beta.1", Some(
                atlas_core::yanked::Yank {
                    version: "1.4.0-beta.1".into(),
                    reason: "Corrupts the workspace file on first launch.".into(),
                    replacement: Some("1.4.0-beta.2".into()),
                },
            )),
        },
        "state": channel_state_at(&file, None),
        "state_override": channel_state_at(&file, Some("alpha")),
        // A profile that never chose a channel: no `update-channel` file, no env override.
        "state_default": channel_state_at(&dir.path().join("none"), None),
    })
}

/// `atlas update`: the CLI, then (via `atlas desktop --sync`) the installed app, rolling the
/// CLI back when the app cannot follow. Returns whether this app's bundle changed on disk
/// and needs a relaunch. `downgrade` installs an older build the followed channel offers
/// (explicit user choice; a plain update never goes down).
#[tauri::command]
pub async fn update_all(
    app: AppHandle,
    downgrade: Option<bool>,
    confirmed: Option<bool>,
) -> Result<bool, String> {
    #[cfg(debug_assertions)]
    if std::env::var_os("ATLAS_DEBUG_FAKE_VERSION").is_some() {
        // i18n-ignore: developer text of debug builds, never shown in a release
        return Err("Updates are disabled while ATLAS_DEBUG_FAKE_VERSION is set".into());
    }
    let before = bundle_stamp();
    // The persisted channel is authoritative: `--channel` is never passed from here.
    // `confirmed`: the user accepted installing a system package from the app's own prompt
    // (`pkexec` then asks for the password); without it the CLI only reports the command.
    let args: &[&str] = match (downgrade == Some(true), confirmed == Some(true)) {
        (true, _) => &["update", "--downgrade", "--yes"],
        (false, true) => &["update", "--yes"],
        (false, false) => &["update"],
    };
    stream(&app, args).await?;
    Ok(before.is_some() && before != bundle_stamp())
}

/// Install/repair the app from the newest release, through the CLI.
#[tauri::command]
pub async fn reinstall_app(app: AppHandle) -> Result<(), String> {
    stream(&app, &["desktop", "--install", "--latest", "--no-open"]).await
}

/// `atlas unlink`: back to the release CLI (and release app, when linked).
#[tauri::command]
pub async fn unlink(app: AppHandle) -> Result<(), String> {
    stream(&app, &["unlink"]).await
}

/// Run by `sh` before the new app is opened, with this process's pid as `$1`: the new app starts only once this one is
/// gone, so no save of ours lands after the new one has read the files. After 10 s it starts anyway (as on Windows).
#[cfg(unix)]
const AFTER_EXIT: &str = r#"n=0; while kill -0 "$1" 2>/dev/null && [ "$n" -lt 100 ]; do sleep 0.1; n=$((n+1)); done; sleep 1; "#;

/// Reopen the (possibly replaced) bundle, then quit this process.
#[tauri::command]
pub fn relaunch(app: AppHandle, answered: Option<bool>) -> Result<(), String> {
    if crate::lifecycle::held_for_unsaved(&app, "relaunch", answered == Some(true)) {
        return Ok(());
    }
    let bundle = atlas_core::paths::installed_app()
        .or_else(own_bundle)
        .ok_or_else(|| t!("native_updates_not_installed"))?;
    // macOS opens the bundle through Launch Services; Linux runs the AppImage/binary in its own session.
    #[cfg(unix)]
    {
        let start = if cfg!(target_os = "macos") {
            r#"/usr/bin/open "$0""#
        } else {
            r#"exec setsid "$0" </dev/null >/dev/null 2>&1"#
        };
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("{AFTER_EXIT}{start}"))
            .arg(&bundle)
            .arg(std::process::id().to_string())
            .stdin(std::process::Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    // Windows: the new exe starts on its own while this one exits. A second instance would
    // find the control socket taken, so give this process a moment to release it.
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new(&bundle);
        cmd.env("ATLAS_RELAUNCH_WAIT_PID", std::process::id().to_string())
            .stdin(std::process::Stdio::null());
        atlas_core::sys::spawn_detached(&mut cmd).map_err(|e| e.to_string())?;
    }
    crate::app_exit::exit(&app, 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{GithubError, newest};

    /// #1590: the terminal host that an update starts held the update's output open, and the screen stayed on
    /// "Updating…" for as long as that host lived.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_update_is_over_when_its_command_exits_whatever_it_left_running() {
        use std::process::Stdio;
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", "echo installed; echo 'no room' >&2; sleep 8 & exit 3"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let heard = parking_lot::Mutex::new(Vec::new());
        let over = super::until_exit(&mut child, |l| {
            heard.lock().push(l.clone());
            Some(l)
        });
        let (status, last) = tokio::time::timeout(std::time::Duration::from_secs(6), over)
            .await
            .expect("still waiting for the output of what the command left running")
            .unwrap();
        assert_eq!((status.code(), last.as_str()), (Some(3), "no room"));
        let mut heard = heard.into_inner();
        heard.sort();
        assert_eq!(heard, ["installed", "no room"]);
    }

    /// The menu sweep lost "Release on GitHub" and "Check now" when GitHub was slow or refused its runner: what is on
    /// Settings ▸ General must not depend on an answer from the network in a sweep's instance.
    #[test]
    fn with_fixed_updates_the_answer_is_the_same_whatever_github_says() {
        let other = || {
            Ok((
                atlas_core::github::ReleaseInfo {
                    tag_name: "v9.9.9".into(),
                    url: "https://example.invalid".into(),
                    published_at: String::new(),
                    body: String::new(),
                },
                None,
            ))
        };
        let refused = || Err(GithubError::Failed("HTTP 403".into()));
        let answered = newest(true, "1.2.3", other).map(|(i, _)| (i.tag_name, i.url));
        let failed = newest(true, "1.2.3", refused).map(|(i, _)| (i.tag_name, i.url));
        assert_eq!(answered.as_ref().ok(), failed.as_ref().ok());
        assert_eq!(answered.unwrap().0, "v1.2.3");
        // Anyone else gets what GitHub says, in both answers.
        assert_eq!(newest(false, "1.2.3", other).unwrap().0.tag_name, "v9.9.9");
        assert!(newest(false, "1.2.3", refused).is_err());
    }
    use super::{InstallGuard, Progress, parse_progress};

    /// The new app reads the workspace once: a save of the old one after that would not reach it.
    #[cfg(unix)]
    #[test]
    fn the_relaunched_app_starts_only_after_the_old_process_is_gone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        std::fs::write(&app, "#!/bin/sh\nif kill -0 \"$PREDECESSOR\" 2>/dev/null; then echo alive; else echo gone; fi\n")
            .unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Outlives the fixed second the relaunch used to wait.
        let mut old = std::process::Command::new("sleep")
            .arg("2")
            .spawn()
            .unwrap();
        let pid = old.id().to_string();
        let reaper = std::thread::spawn(move || old.wait());
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("{}exec \"$0\"", super::AFTER_EXIT))
            .arg(&app)
            .arg(&pid)
            .env("PREDECESSOR", &pid)
            .output()
            .unwrap();
        reaper.join().unwrap().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "gone\n");
    }

    #[test]
    fn progress_lines_parse_and_plain_lines_do_not() {
        assert_eq!(
            parse_progress("@@atlas phase install-cli"),
            Some(Progress::Phase {
                id: "install-cli".into()
            })
        );
        assert_eq!(
            parse_progress("@@atlas bytes 1024 4096"),
            Some(Progress::Bytes {
                done: 1024,
                total: 4096
            })
        );
        assert_eq!(
            parse_progress("@@atlas rollback restored"),
            Some(Progress::Rollback {
                state: "restored".into()
            })
        );
        assert_eq!(
            parse_progress("@@atlas host needs-restart 2"),
            Some(Progress::Host {
                state: "needs-restart".into(),
                live: 2
            })
        );
        assert_eq!(
            parse_progress("@@atlas managed package"),
            Some(Progress::Managed {
                how: "package".into(),
                manager: None,
                installable: false,
                command: None,
            })
        );
        // The wire shape the frontend reads: `{kind:"managed", how}`.
        assert_eq!(
            serde_json::to_value(parse_progress("@@atlas managed homebrew").unwrap()).unwrap(),
            serde_json::json!({"kind": "managed", "how": "homebrew"})
        );
        for bad in [
            "◆ Downloading v1",
            "@@atlas bytes x 1",
            "@@atlas bytes 1",
            "@@atlas nope 1",
            "@@atlas phase",
            "@@atlas managed",
        ] {
            assert_eq!(parse_progress(bad), None, "{bad}");
        }
    }

    /// #278 contract: `apps/desktop/src/lib/__fixtures__/managed-progress.json` is the REAL
    /// serialization of what the app emits for a package install. The lines are exactly what
    /// `update_core::managed_package_line` prints (pinned by its test in `atlas-cli`).
    #[test]
    fn managed_package_progress_is_the_real_serialization_the_frontend_reads() {
        let apt = parse_progress(
            "@@atlas managed package apt install sudo apt install ./atlas_1.6.0_amd64.deb",
        )
        .unwrap();
        let manual = parse_progress(
            "@@atlas managed package pacman manual sudo pacman -U codeatlas-atlas-bin-1.6.0-1-x86_64.pkg.tar.zst",
        )
        .unwrap();
        assert_eq!(
            apt,
            Progress::Managed {
                how: "package".into(),
                manager: Some("apt".into()),
                installable: true,
                command: Some("sudo apt install ./atlas_1.6.0_amd64.deb".into()),
            }
        );
        let fixture = serde_json::json!({
            "apt": apt,
            "pacman_manual": manual,
            "homebrew": parse_progress("@@atlas managed homebrew").unwrap(),
        });
        assert_eq!(
            fixture["pacman_manual"]["installable"],
            serde_json::Value::Null
        );
        assert_eq!(
            fixture["pacman_manual"]["command"],
            "sudo pacman -U codeatlas-atlas-bin-1.6.0-1-x86_64.pkg.tar.zst"
        );
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__/managed-progress.json");
        // Same convention as git_review's fixture: tab-indented (the frontend's style), compared
        // with the committed file, rewritten only with UPDATE_FIXTURES=1.
        let mut buf = Vec::new();
        let mut ser = serde_json::Serializer::with_formatter(
            &mut buf,
            serde_json::ser::PrettyFormatter::with_indent(b"\t"),
        );
        serde::Serialize::serialize(&fixture, &mut ser).unwrap();
        let fresh = String::from_utf8(buf).unwrap() + "\n";
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &fresh).unwrap();
        }
        let committed = std::fs::read_to_string(&path)
            .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it");
        let committed: serde_json::Value = serde_json::from_str(&committed).unwrap();
        assert_eq!(
            committed, fixture,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
    }

    #[test]
    fn only_one_install_at_a_time() {
        let first = InstallGuard::take().expect("free");
        assert!(InstallGuard::take().is_err(), "second install is refused");
        drop(first);
        InstallGuard::take().expect("free again after the first ends");
    }

    use super::{Flavor, action_of, channel_state_at, fixture_views, set_channel_at};
    use atlas_core::channel::{Action, Channel};

    #[test]
    fn action_of_is_update_only_for_a_strictly_newer_offer() {
        // (offered, installed) → action
        let table = [
            ("1.4.0", Some("1.3.0"), Action::Update),
            ("1.3.0", Some("1.3.0"), Action::None),
            ("1.3.0", Some("1.4.0"), Action::Downgrade),
            // prereleases sort before their release
            ("1.4.0", Some("1.4.0-rc.1"), Action::Update),
            ("1.4.0-rc.1", Some("1.4.0"), Action::Downgrade),
            ("1.4.0-alpha.10", Some("1.4.0-alpha.9"), Action::Update),
            ("1.4.0-alpha.9", Some("1.4.0-alpha.10"), Action::Downgrade),
            // build metadata is not precedence
            ("1.3.0+b2", Some("1.3.0+b1"), Action::None),
            // unknown installed or garbage → never an update
            ("1.4.0", None, Action::None),
            ("1.4.0", Some("garbage"), Action::None),
            ("garbage", Some("1.3.0"), Action::None),
        ];
        for (offered, installed, want) in table {
            assert_eq!(
                action_of(offered, installed),
                want,
                "{offered} vs {installed:?}"
            );
        }
    }

    #[test]
    fn flavor_only_upgrade_counts_as_behind() {
        let f = Flavor::of(Action::Update);
        assert!(f.behind && !f.ahead);
        let f = Flavor::of(Action::Downgrade);
        assert!(!f.behind && f.ahead);
        let f = Flavor::of(Action::None);
        assert!(!f.behind && !f.ahead);
    }

    #[test]
    fn channel_set_rejects_bad_names_and_never_touches_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("update-channel");
        for bad in ["", "nightly", "Stabl", "canary"] {
            assert!(set_channel_at(&file, bad, None).is_err(), "{bad:?}");
        }
        assert!(!file.exists(), "a rejected name writes nothing");
    }

    #[test]
    fn channel_set_persists_through_atlas_core_and_is_case_insensitive() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested/update-channel");
        assert_eq!(set_channel_at(&file, "Beta", None).unwrap(), Channel::Beta);
        assert_eq!(atlas_core::channel::read_from(&file), Channel::Beta);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "beta\n");
        assert_eq!(
            set_channel_at(&file, "stable", None).unwrap(),
            Channel::Stable
        );
        assert_eq!(atlas_core::channel::read_from(&file), Channel::Stable);
    }

    #[test]
    fn channel_set_refuses_while_the_env_override_is_active() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("update-channel");
        let err = set_channel_at(&file, "beta", Some("alpha")).unwrap_err();
        assert!(err.contains("ATLAS_UPDATE_CHANNEL"), "{err}");
        assert!(!file.exists(), "nothing is persisted under an override");
        // an invalid override is ignored by atlas-core, so it does not block
        assert_eq!(
            set_channel_at(&file, "beta", Some("bogus")).unwrap(),
            Channel::Beta
        );
    }

    #[test]
    fn channel_state_reports_stored_channel_stage_and_override() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("update-channel");
        atlas_core::channel::write_to(&file, Channel::Alpha).unwrap();
        let st = channel_state_at(&file, None);
        assert_eq!(st.channel, Channel::Alpha);
        assert!(!st.env_override);
        assert_eq!(st.stage, atlas_core::channel::stage());
        assert_eq!(st.stage_note, atlas_core::channel::stage_note());
        let st = channel_state_at(&file, Some("beta"));
        assert_eq!(st.channel, Channel::Beta, "the override wins");
        assert!(st.env_override);
        assert!(
            !channel_state_at(&file, Some("bogus")).env_override,
            "invalid override is ignored"
        );
    }

    /// Pre-GA default: an app whose user never chose a channel (no `~/.atlas/update-channel`, no
    /// env override) follows Alpha, so the card marked "Following" is Alpha's. An explicit Stable
    /// stays Stable.
    #[test]
    fn channel_state_without_a_file_follows_the_default_and_keeps_an_explicit_stable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("update-channel");
        let st = channel_state_at(&file, None);
        assert_eq!(st.channel, Channel::Alpha);
        assert!(!st.env_override);
        atlas_core::channel::write_to(&file, Channel::Stable).unwrap();
        assert_eq!(channel_state_at(&file, None).channel, Channel::Stable);
    }

    #[test]
    fn offline_cards_carry_the_copy_and_offer_nothing() {
        let v = super::update_channels_offline();
        assert_eq!(
            v.iter().map(|c| c.channel).collect::<Vec<_>>(),
            Channel::ALL
        );
        for c in &v {
            assert!(c.offered.is_none() && c.tag.is_none());
            assert_eq!(c.action, Action::None);
            assert!(!c.promise.is_empty() && !c.switch_to.is_empty());
        }
    }

    /// Contract with the frontend: `apps/desktop/src/lib/__fixtures__/channel-views.json` is the
    /// REAL serialization of `ChannelView` (and the channel state). The TS test parses that file,
    /// so a rename on either side fails a test. `UPDATE_FIXTURES=1` regenerates it.
    #[test]
    fn channel_views_fixture_is_the_real_serialization() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__/channel-views.json");
        // Tab-indented, as `bun fmt --check src` (useTabs) wants the committed file.
        let mut buf = Vec::new();
        let mut ser = serde_json::Serializer::with_formatter(
            &mut buf,
            serde_json::ser::PrettyFormatter::with_indent(b"\t"),
        );
        serde::Serialize::serialize(&fixture_views(), &mut ser).unwrap();
        let fresh = String::from_utf8(buf).unwrap() + "\n";
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &fresh).unwrap();
        }
        let committed = std::fs::read_to_string(&path)
            .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it");
        // Compare values, not bytes: whether `json!` keeps insertion order depends on which crates
        // of the build enable serde_json's `preserve_order` (`cargo test -p atlas-desktop` and
        // `cargo test --workspace` differ), and key order is not part of the contract.
        let committed: serde_json::Value = serde_json::from_str(&committed).unwrap();
        let fresh: serde_json::Value = serde_json::from_str(&fresh).unwrap();
        assert_eq!(
            committed, fresh,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
    }
}
