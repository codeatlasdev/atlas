//! `atlas crew browsers install|status <ssh-target>`: the browsers behind a crewmate's `capture` tool.
//!
//! Playwright's own chromium and webkit (not the distro's), pinned to one exact version
//! (`atlas_host::crew::capture::PLAYWRIGHT_VERSION`), live in `/usr/local/lib/atlas-crew/capture/`
//! (`layout::CAPTURE_DIR`) next to the runner script hostd runs **as the crewmate** it captures for: a
//! crewmate cannot enter the crew home, so the runtime is owned by the crew user and readable by everyone
//! (#693). A server that has it in the crew home (`<crew home>/.atlas/capture/`, before #693) is moved by
//! `install`.
//!
//! **Atlas owns the Node.js the runtime runs on**, like it pins Playwright: one official LTS binary release
//! (`NODE_VERSION`, from nodejs.org, checked against a sha256 written in the code per CPU) is unpacked into
//! `<capture dir>/node/`, and `npm ci`, the browser download, the probe and hostd's runner all use
//! `<capture dir>/node/bin/node` by its absolute path. Nothing depends on the server's `node` (Ubuntu 22.04 has 12, 24.04
//! has 18, and Bun leaves a `node` shim that is not Node), on its `PATH`, or on which user runs it.
//!
//! **No npm code runs as root.** Everything that touches Playwright runs as the crew user: `npm ci`
//! from an embedded lockfile (npm verifies every tarball against its integrity hash), the browser
//! download, and `playwright install-deps --dry-run`, which only reports which system libraries are
//! missing. Atlas reads that report ([`super::apt`]) and the single command that runs as root is an
//! `apt-get install` that atlas builds itself from the validated package names. The scripts are pure
//! functions, pinned by tests; `atlas crew install --browsers` runs the same [`install`].

use anyhow::{Result, bail};
use atlas_host::crew::capture::{
    DETECTORS_MJS, NODE_SHA256_ARM64, NODE_SHA256_X64, NODE_VERSION, PACKAGE_LOCK,
    PLAYWRIGHT_VERSION, RUNNER_MJS, package_json,
};
use atlas_host::crew::spawn::layout::CAPTURE_DIR;
use atlas_i18n::t;
use clap::{Args, Subcommand};

use crate::commands::AtlasCommand;
use crate::commands::deploy::remote::{Output, Remote};

use super::apt::{self, Deps};
use super::layout::WHICH_USER;
use super::privileged::Priv;

/// Free space (MB) the Node.js download needs in the capture dir's file system: the tarball (60) and the unpacked tree (250).
const NODE_NEED_MB: u32 = 400;
/// Free space (MB) chromium and webkit need there, with Playwright's package.
const BROWSERS_NEED_MB: u32 = 1800;

/// Exit codes of [`node_install_script`], which [`install_node`] turns into a message that names the cause and the next command.
const NODE_ARCH: i32 = 3;
const NODE_NO_DOWNLOADER: i32 = 4;
const NODE_DOWNLOAD: i32 = 5;
const NODE_CHECKSUM: i32 = 6;
const NODE_WONT_RUN: i32 = 7;
const DISK: i32 = 9;

/// Where Node.js is downloaded from, and the host a firewall must let the server reach.
const NODE_HOST: &str = "nodejs.org";
/// Where Playwright downloads its browsers from (1.65), and where npm gets the package.
const BROWSERS_HOST: &str = "cdn.playwright.dev";
const NPM_HOST: &str = "registry.npmjs.org";

#[derive(Debug, Args)]
pub struct BrowsersArgs {
    #[command(subcommand)]
    pub command: BrowsersCommands,
}

#[derive(Debug, Subcommand)]
pub enum BrowsersCommands {
    /// Install Playwright's chromium and webkit (pinned) for the `capture` tool; sudo only for `apt-get install` of the libraries
    Install(TargetArgs),
    /// Say what the capture tool is missing on a server: its Node.js, the runner, the browsers, their libraries
    Status(TargetArgs),
}

#[derive(Debug, Args)]
pub struct TargetArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    /// SSH port (default 22). Used when the server listens on a non-standard port.
    #[arg(long, default_value_t = 22)]
    pub port: u16,
    /// Private key to sign in with (`ssh -i`), instead of the ones ssh finds by itself.
    #[arg(long)]
    pub identity: Option<std::path::PathBuf>,
    /// Read the sudo password from stdin instead of requiring passwordless sudo.
    /// Used by Atlas Desktop; the password is NEVER placed on argv.
    #[arg(long, hide = true)]
    pub sudo_password_stdin: bool,
}

impl TargetArgs {
    pub(super) fn remote(&self) -> Remote {
        Remote::crew(&self.ssh_target, self.port).with_identity(self.identity.clone())
    }

    /// `sudo -u <crew user>` runs in `install` and `status`: make sudo work before either, with the
    /// password on every call when Atlas Desktop sent one.
    pub(super) async fn privileged<'a>(&self, r: &'a Remote, command: &str) -> Result<Priv<'a>> {
        Priv::prepare(
            r,
            &self.ssh_target,
            self.sudo_password_stdin,
            &format!("{command} {}", self.ssh_target),
        )
        .await
    }
}

impl AtlasCommand for BrowsersArgs {
    async fn run(self) -> Result<()> {
        match self.command {
            BrowsersCommands::Install(a) => {
                let r = a.remote();
                let p = a.privileged(&r, "atlas crew browsers install").await?;
                install(&p, &a.ssh_target).await
            }
            BrowsersCommands::Status(a) => {
                let r = a.remote();
                let p = a.privileged(&r, "atlas crew browsers status").await?;
                status(&p, &a.ssh_target).await
            }
        }
    }
}

/// Shell prelude of every script: `u` is the crew user, `d` the capture runtime
/// ([`CAPTURE_DIR`]), `n` the Node.js bin dir inside it, `as` runs a command as the crew user with the browsers in the
/// capture dir (the same environment hostd gives the runner) and a `PATH` of the runtime's Node first and the system's
/// directories after it: nothing from the ssh login's `PATH` (a Bun `node` shim, a `~/.local/bin`), and a script that runs
/// `node` by its bare name (npm's own `#!/usr/bin/env node`, a Playwright install hook) still gets the runtime's.
fn prelude() -> String {
    format!(
        "u=$({WHICH_USER}); d={CAPTURE_DIR}; n=\"$d/node/bin\"; \
         as() {{ sudo -u \"$u\" env PATH=\"$n:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\" PLAYWRIGHT_BROWSERS_PATH=\"$d/browsers\" \"$@\"; }}; "
    )
}

/// As the crew user: exit 0 when the capture dir has the pinned Node.js (the one `NODE_VERSION` says) and its npm runs,
/// 1 otherwise. `install` skips the download when it is there; `update` fetches it where the runtime is and it is not.
pub fn node_present_script() -> String {
    format!(
        "{}[ \"$(as \"$n/node\" --version 2>/dev/null)\" = v{NODE_VERSION} ] && as \"$n/npm\" --version >/dev/null 2>&1",
        prelude()
    )
}

/// Shell that exits [`DISK`] (printing `<free MB> <dir>`) when the file system of the capture dir has less than `need_mb` free.
fn disk_check(need_mb: u32) -> String {
    format!(
        "free=$(df -Pk \"$d\" | tail -n 1 | tr -s ' ' | cut -d' ' -f4); free=$((${{free:-0}} / 1024)); \
         if [ \"$free\" -lt {need_mb} ]; then echo \"$free $d\"; exit {DISK}; fi; "
    )
}

/// As the crew user: put the pinned Node.js into `<capture dir>/node/`. Idempotent (nothing is downloaded when it is
/// there), and a download that is killed half way leaves the old `node/` (or none) and a `.node-*` scratch folder the next
/// run removes: the new tree is unpacked beside the old and moved in only once it **runs** and the tarball's sha256 is the
/// one pinned in this atlas (never a checksum read from the same download). Exit codes (the text before them is the
/// reason): [`NODE_ARCH`] a CPU or OS nodejs.org has no build for, [`NODE_NO_DOWNLOADER`] no `curl` and no `wget`,
/// [`DISK`] too little room, [`NODE_DOWNLOAD`] curl or wget failed, [`NODE_CHECKSUM`] the file is not the pinned one
/// (stdout: `<pinned> <got>`), [`NODE_WONT_RUN`] it unpacked and did not start (an old glibc, a `noexec` mount).
pub fn node_install_script() -> String {
    format!(
        "{prelude}a=; sum=; \
         case \"$(uname -m)\" in x86_64|amd64) a=x64; sum={x64};; aarch64|arm64) a=arm64; sum={arm};; esac; \
         if [ \"$(uname -s)\" != Linux ] || [ -z \"$a\" ]; then echo \"$(uname -s) $(uname -m)\"; exit {NODE_ARCH}; fi; \
         v=v{NODE_VERSION}; \
         if {present}; then echo \"Node.js $v is already in $n\"; exit 0; fi; \
         {disk}\
         as sh -c 'rm -rf \"$1\"/.node-* \"$1\"/node.old' _ \"$d\"; \
         t=\"$d/.node-$$\"; as mkdir -p \"$t\" || exit 1; \
         url=https://{NODE_HOST}/dist/v{NODE_VERSION}/node-v{NODE_VERSION}-linux-$a.tar.gz;  \
         if command -v curl >/dev/null 2>&1; then \
           as curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 20 -o \"$t/node.tgz\" \"$url\"; \
         elif command -v wget >/dev/null 2>&1; then \
           as wget -q -T 30 -t 3 -O \"$t/node.tgz\" \"$url\"; \
         else as rm -rf \"$t\"; exit {NODE_NO_DOWNLOADER}; fi \
         || {{ as rm -rf \"$t\"; exit {NODE_DOWNLOAD}; }}; \
         got=$(as sha256sum \"$t/node.tgz\" | cut -d' ' -f1); \
         if [ \"$got\" != \"$sum\" ]; then as rm -rf \"$t\"; echo \"$sum $got\"; exit {NODE_CHECKSUM}; fi; \
         as tar -xzf \"$t/node.tgz\" -C \"$t\" --no-same-owner || {{ as rm -rf \"$t\"; exit 1; }}; \
         new=\"$t/node-$v-linux-$a\"; \
         ran=$(as \"$new/bin/node\" --version 2>&1); \
         if [ \"$ran\" != \"$v\" ]; then as rm -rf \"$t\"; echo \"$ran\"; exit {NODE_WONT_RUN}; fi; \
         as chmod -R a+rX \"$new\" \
         && {{ [ ! -e \"$d/node\" ] || as mv \"$d/node\" \"$d/node.old\"; }} \
         && as mv \"$new\" \"$d/node\" \
         && as rm -rf \"$t\" \"$d/node.old\"",
        prelude = prelude(),
        disk = disk_check(NODE_NEED_MB),
        present = "{ [ \"$(as \"$n/node\" --version 2>/dev/null)\" = \"$v\" ] && as \"$n/npm\" --version >/dev/null 2>&1; }",
        x64 = NODE_SHA256_X64,
        arm = NODE_SHA256_ARM64,
    )
}

/// As root, the one thing here that is not the crew user's: the capture runtime's directory, owned by the crew user and
/// readable by every crewmate (`install -d`, which also creates `/usr/local/lib/atlas-crew` on a server that has none
/// yet). On a server that has the runtime in the crew home from before #693 that tree is moved here **as the crew user**
/// (`cp -a` and `rm -rf` are `sudo -u`): it is the crew user's own tree and the new directory is its own, so root copies and
/// removes nothing a link in them could point elsewhere. Copied, then the old one removed; a failure between the two leaves
/// both. No npm code runs.
pub fn capture_root_script() -> String {
    format!(
        "u=$({WHICH_USER}); d={CAPTURE_DIR}; old=/var/lib/$u/.atlas/capture; \
         sudo install -d -m 0755 -o \"$u\" -g \"$u\" \"$d\" && \
         if [ -f \"$old/runner.mjs\" ] && [ ! -e \"$d/runner.mjs\" ]; then \
           sudo -u \"$u\" cp -a \"$old/.\" \"$d/\" && sudo -u \"$u\" rm -rf \"$old\"; fi"
    )
}

/// As the crew user: the capture dir and its `browsers/` exist. Idempotent.
pub fn mkdir_script() -> String {
    format!("{}as mkdir -p \"$d/browsers\"", prelude())
}

/// As the crew user: write `file` of the capture dir from stdin (the caller pipes the text; a
/// rewrite of the same text is harmless). `file` is one of our four constants, never user input.
pub fn write_file_script(file: &str) -> String {
    format!("{}as sh -c 'cat > \"$1\"' _ \"$d/{file}\"", prelude())
}

/// Every file of the capture dir that atlas writes, as `(name, text)`: what `install` puts there.
pub fn capture_files() -> [(&'static str, String); 4] {
    [
        ("package.json", package_json()),
        ("package-lock.json", PACKAGE_LOCK.to_string()),
        ("runner.mjs", RUNNER_MJS.to_string()),
        ("detectors.mjs", DETECTORS_MJS.to_string()),
    ]
}

/// The files `atlas crew update` rewrites on a server that already has the capture dir: the runner
/// and what it imports. Not the package or its lock: they only move together with `npm ci` (which
/// `install` runs; `status` says when the pinned Playwright differs), and the runner and the
/// detectors need no npm. Taken from [`capture_files`], so the two never disagree about the text.
pub fn refresh_files() -> Vec<(&'static str, String)> {
    capture_files()
        .into_iter()
        .filter(|(n, _)| matches!(*n, "runner.mjs" | "detectors.mjs"))
        .collect()
}

/// As the crew user: exit 0 when the capture dir has a runner (browsers were installed here), 1
/// otherwise. `update` refreshes the runner only where there is one.
pub fn capture_present_script() -> String {
    format!("{}as test -f \"$d/runner.mjs\"", prelude())
}

/// What [`refresh`] did on a server that has the capture dir.
pub struct Refreshed {
    /// The pinned Node.js was not there (a runtime from before atlas owned its Node) and was downloaded now.
    pub node_installed: bool,
    /// Why the pinned Node.js could not be installed: the runtime has no Node hostd will start until
    /// `atlas crew browsers install` is run. The update itself is done, so this is a warning, not a failure of it.
    pub node_failed: Option<anyhow::Error>,
}

/// Bring a server that has the capture dir up to this atlas: its `runner.mjs` and `detectors.mjs`, written as the crew
/// user with the script `install` uses, and the pinned Node.js ([`install_node`]) when the runtime has none: hostd starts
/// `<capture dir>/node/bin/node` and nothing else, so a runtime from before that needs it. No root (but the two packages of
/// a server with neither curl nor wget), no npm, no browser download. A server without the capture dir is left alone: `None`.
pub async fn refresh(r: &Priv<'_>, target: &str) -> Result<Option<Refreshed>> {
    let o = r.exec(&capture_present_script()).await?;
    if o.code == 255 {
        bail!(
            "{}",
            t!(
                "cmd_crew_cannot_reach",
                target = target,
                reason = o.stderr.trim()
            )
        );
    }
    if o.code != 0 {
        return Ok(None);
    }
    for (file, text) in refresh_files() {
        let o = r
            .exec_stdin(&write_file_script(file), Some(text.as_bytes()))
            .await?;
        if o.code != 0 {
            return Err(fail(Failed::WriteFile(file), target, &o));
        }
    }
    if r.exec(&node_present_script()).await?.code == 0 {
        return Ok(Some(Refreshed {
            node_installed: false,
            node_failed: None,
        }));
    }
    Ok(Some(match install_node(r, target).await {
        Ok(()) => Refreshed {
            node_installed: true,
            node_failed: None,
        },
        Err(e) => Refreshed {
            node_installed: false,
            node_failed: Some(e),
        },
    }))
}

/// As the crew user: install exactly what `package-lock.json` says. `npm ci`, never `npm install`:
/// it refuses a lock that disagrees with `package.json`, deletes `node_modules` first, and checks
/// every tarball against the integrity hash in the lock. No browser download here. npm is the runtime's own
/// (`$n/npm`), by its path.
pub fn npm_ci_script() -> String {
    format!(
        "{}cd \"$d\" && as env PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \"$n/npm\" ci --no-audit --no-fund --silent && as chmod -R a+rX \"$d/node_modules\"",
        prelude()
    )
}

/// As the crew user: download chromium and webkit into the capture dir's `browsers/` with the
/// locally installed (locked) Playwright, `--no-install` so npx can never fetch another one.
pub fn browsers_download_script() -> String {
    format!(
        "{prelude}for e in chromium webkit; do ls \"$d/browsers\" 2>/dev/null | grep -q \"^$e\" || have=no; done; \
         [ \"${{have:-yes}}\" = yes ] || {{ {disk}}}; \
         cd \"$d\" && as \"$n/npx\" --no-install playwright install chromium webkit && as chmod -R a+rX \"$d/browsers\"",
        prelude = prelude(),
        disk = disk_check(BROWSERS_NEED_MB),
    )
}

/// As the crew user: ask the locked Playwright which system libraries are missing. It only reads
/// (`apt-get install -s` underneath) and prints a list, whose exit code is 1 when something is
/// missing, so the script always exits 0 and atlas reads the text ([`apt::parse_dry_run`]).
pub fn deps_dry_run_script() -> String {
    format!(
        "{}cd \"$d\" && as \"$n/npx\" --no-install playwright install-deps --dry-run chromium webkit; exit 0",
        prelude()
    )
}

/// What `status` runs: one line per missing piece on stdout, nothing when all is there; exit 1
/// when anything is. The last check launches each installed engine once, which is what finds a
/// missing system library (the browser is there but cannot start).
pub fn status_script() -> String {
    format!(
        "{prelude}miss=0; m() {{ echo \"$1\"; miss=1; }}; \
         nv=$(as \"$n/node\" --version 2>/dev/null | head -n 1); \
         if [ -z \"$nv\" ]; then m \"node: Node.js v{node} is not installed in the capture runtime, run atlas crew browsers install\"; \
         elif [ \"$nv\" != v{node} ]; then m \"node: the capture runtime has $nv, atlas wants v{node}, run atlas crew browsers install\"; \
         else as \"$n/npm\" --version >/dev/null 2>&1 || m \"npm: the capture runtime's Node.js has no working npm, run atlas crew browsers install\"; fi; \
         [ -f \"$d/runner.mjs\" ] || m 'runner: missing, run atlas crew browsers install'; \
         [ -f \"$d/detectors.mjs\" ] || m 'detectors: missing (the runner imports it), run atlas crew browsers install'; \
         if [ ! -d \"$d/node_modules/playwright\" ]; then m 'playwright: package missing, run atlas crew browsers install'; \
         else v=$(sed -n 's/.*\"version\": *\"\\([^\"]*\\)\".*/\\1/p' \"$d/node_modules/playwright/package.json\" | head -n1); \
         [ \"$v\" = {pin} ] || m \"playwright: $v installed, atlas wants {pin}: run atlas crew browsers install\"; fi; \
         for e in chromium webkit; do \
           ls \"$d/browsers\" 2>/dev/null | grep -q \"^$e\" || m \"browsers: $e missing, run atlas crew browsers install\"; done; \
         if [ $miss = 0 ]; then \
           for e in chromium webkit; do \
             err=$(cd \"$d\" && as \"$n/node\" -e \
               \"require('playwright').$e.launch().then(b=>b.close()).catch(e=>{{console.error(String(e.message).split('\\n')[0]);process.exit(1)}})\" 2>&1) \
               || m \"deps: $e does not start ($err): run atlas crew browsers install\"; \
           done; \
         fi; \
         exit $miss",
        prelude = prelude(),
        node = NODE_VERSION,
        pin = PLAYWRIGHT_VERSION,
    )
}

/// What failed on the server, one message each (a verb phrase glued to a step name cannot be translated).
enum Failed<'a> {
    CaptureDir,
    WriteFile(&'a str),
    NpmCi,
    PlaywrightInstall,
    InstallDeps,
    AptUpdate,
    AptInstall,
}

fn fail(what: Failed, target: &str, o: &Output) -> anyhow::Error {
    let reason = if o.stderr.trim().is_empty() {
        o.stdout.trim()
    } else {
        o.stderr.trim()
    };
    let text = match what {
        Failed::CaptureDir => t!(
            "cmd_crew_browsers_fail_capture_dir",
            target = target,
            reason = reason
        ),
        Failed::WriteFile(file) => t!(
            "cmd_crew_browsers_fail_write_file",
            file = file,
            target = target,
            reason = reason
        ),
        Failed::NpmCi => t!(
            "cmd_crew_browsers_fail_npm_ci",
            target = target,
            host = NPM_HOST,
            reason = reason
        ),
        Failed::PlaywrightInstall => t!(
            "cmd_crew_browsers_fail_playwright_install",
            target = target,
            host = BROWSERS_HOST,
            reason = reason
        ),
        Failed::InstallDeps => t!(
            "cmd_crew_browsers_fail_install_deps",
            target = target,
            reason = reason
        ),
        Failed::AptUpdate | Failed::AptInstall if apt_lock_held(reason) => {
            t!(
                "cmd_crew_browsers_fail_apt_lock",
                target = target,
                reason = reason
            )
        }
        Failed::AptUpdate => t!(
            "cmd_crew_browsers_fail_apt_update",
            target = target,
            reason = reason
        ),
        Failed::AptInstall => t!(
            "cmd_crew_browsers_fail_apt_install",
            target = target,
            reason = reason
        ),
    };
    anyhow::anyhow!("{text}")
}

/// `apt-get` could not take its lock: another apt or dpkg (unattended-upgrades, a package manager) was running for the
/// whole wait ([`apt::root_script`] waits for it).
fn apt_lock_held(reason: &str) -> bool {
    reason.contains("Could not get lock") || reason.contains("Unable to acquire the dpkg")
}

/// The message of a failed [`node_install_script`]: what happened on this server and what to run next, by its exit code.
/// `o.stdout` carries the detail the script printed before it exited, `o.stderr` what curl, wget or the shell said.
fn node_failure(o: &Output, target: &str) -> anyhow::Error {
    let out = o.stdout.trim();
    let err = if o.stderr.trim().is_empty() {
        out
    } else {
        o.stderr.trim()
    };
    let version = NODE_VERSION;
    let text = match o.code {
        NODE_ARCH => t!(
            "cmd_crew_browsers_fail_node_arch",
            target = target,
            platform = out
        ),
        NODE_NO_DOWNLOADER => t!("cmd_crew_browsers_fail_node_no_downloader", target = target),
        DISK => {
            let (free, dir) = out.split_once(' ').unwrap_or((out, ""));
            t!(
                "cmd_crew_browsers_fail_disk",
                target = target,
                free = free,
                dir = dir,
                need = NODE_NEED_MB
            )
        }
        NODE_DOWNLOAD => t!(
            "cmd_crew_browsers_fail_node_download",
            target = target,
            host = NODE_HOST,
            version = version,
            reason = err
        ),
        NODE_CHECKSUM => {
            let (want, got) = out.split_once(' ').unwrap_or((out, ""));
            t!(
                "cmd_crew_browsers_fail_node_checksum",
                target = target,
                version = version,
                host = NODE_HOST,
                want = want,
                got = got
            )
        }
        NODE_WONT_RUN => t!(
            "cmd_crew_browsers_fail_node_wont_run",
            target = target,
            version = version,
            reason = out
        ),
        _ => t!(
            "cmd_crew_browsers_fail_node_file",
            target = target,
            reason = err
        ),
    };
    anyhow::anyhow!("{text}")
}

/// Put the pinned Node.js into the capture runtime of `target` (see [`node_install_script`]). A server with neither `curl` nor
/// `wget` gets the two packages that make `curl https://` work first, through the one root command this module runs
/// ([`apt::root_script`] of fixed names). Used by `install` and by `atlas crew update` on a server that has the runtime.
pub async fn install_node(r: &Priv<'_>, target: &str) -> Result<()> {
    let mut o = r.exec(&node_install_script()).await?;
    if o.code == NODE_NO_DOWNLOADER {
        let names = ["ca-certificates".to_string(), "curl".to_string()];
        let apt = r.exec(&apt::root_script(&names)?).await?;
        if apt.code != 0 {
            return Err(fail(Failed::AptInstall, target, &apt));
        }
        o = r.exec(&node_install_script()).await?;
    }
    if o.code != 0 {
        return Err(node_failure(&o, target));
    }
    Ok(())
}

/// Install the capture runtime on the host. Idempotent: run it again to repair or to move to a new
/// pinned version. Shared with `atlas crew install --browsers`.
pub async fn install(r: &Priv<'_>, target: &str) -> Result<()> {
    let step = |m: &str| eprintln!("\x1b[36m▸\x1b[0m {m}");

    step(&t!("cmd_crew_browsers_step_dir"));
    let o = r.exec(&capture_root_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::CaptureDir, target, &o));
    }
    let o = r.exec(&mkdir_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::CaptureDir, target, &o));
    }

    step(&t!("cmd_crew_browsers_step_node", version = NODE_VERSION));
    install_node(r, target).await?;

    for (file, text) in capture_files() {
        let o = r
            .exec_stdin(&write_file_script(file), Some(text.as_bytes()))
            .await?;
        if o.code != 0 {
            return Err(fail(Failed::WriteFile(file), target, &o));
        }
    }

    step(&t!(
        "cmd_crew_browsers_step_npm",
        version = PLAYWRIGHT_VERSION
    ));
    let o = r.exec(&npm_ci_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::NpmCi, target, &o));
    }

    step(&t!("cmd_crew_browsers_step_download"));
    let o = r.exec(&browsers_download_script()).await?;
    if o.code == DISK {
        let (free, dir) = o.stdout.trim().split_once(' ').unwrap_or_default();
        bail!(
            "{}",
            t!(
                "cmd_crew_browsers_fail_disk",
                target = target,
                free = free,
                dir = dir,
                need = BROWSERS_NEED_MB
            )
        );
    }
    if o.code != 0 {
        return Err(fail(Failed::PlaywrightInstall, target, &o));
    }

    step(&t!("cmd_crew_browsers_step_apt_update"));
    let o = r.exec(&apt::update_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::AptUpdate, target, &o));
    }

    step(&t!("cmd_crew_browsers_step_deps"));
    let o = r.exec(&deps_dry_run_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::InstallDeps, target, &o));
    }
    match apt::parse_dry_run(&o.stdout)? {
        Deps::Ready => step(&t!("cmd_crew_browsers_step_deps_ready")),
        Deps::Missing(names) => {
            step(&t!("cmd_crew_browsers_step_apt", count = names.len()));
            let o = r.exec(&apt::root_script(&names)?).await?;
            if o.code != 0 {
                return Err(fail(Failed::AptInstall, target, &o));
            }
        }
    }

    println!(
        "\x1b[32m✓\x1b[0m {}",
        t!("cmd_crew_browsers_ready", target = target)
    );
    Ok(())
}

/// What `status` prints on stdout for the host's answer (`code`, `stdout` of the status script): the ready line, or
/// one red `✗ ` line per missing piece. Not a success when the script said nothing and failed, or ssh failed (255).
/// Atlas Desktop reads exactly this text (`apps/desktop/src/lib/crew/browsers.ts`).
fn status_report(target: &str, code: Option<i32>, stdout: &str) -> Result<String> {
    let lines = stdout.trim();
    if code == Some(255) {
        bail!("{}", t!("cmd_crew_cannot_reach_bare", target = target));
    }
    if lines.is_empty() {
        if code == Some(0) {
            return Ok(format!(
                "\x1b[32m✓\x1b[0m {}\n",
                t!(
                    "cmd_crew_browsers_capture_ready",
                    target = target,
                    version = PLAYWRIGHT_VERSION
                )
            ));
        }
        bail!("{}", t!("cmd_crew_check_failed", target = target));
    }
    Ok(lines
        .lines()
        .map(|l| format!("\x1b[31m✗\x1b[0m {l}\n"))
        .collect())
}

async fn status(r: &Priv<'_>, target: &str) -> Result<()> {
    let o = r.exec(&status_script()).await?;
    if o.code == 255 {
        bail!(
            "{}",
            t!(
                "cmd_crew_cannot_reach",
                target = target,
                reason = o.stderr.trim()
            )
        );
    }
    if o.stdout.trim().is_empty() && o.code != 0 {
        bail!(
            "{}",
            t!(
                "cmd_crew_check_failed_reason",
                target = target,
                reason = o.stderr.trim()
            )
        );
    }
    print!("{}", status_report(target, Some(o.code), &o.stdout)?);
    if o.code != 0 {
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(hay: &str, needle: &str) -> usize {
        hay.matches(needle).count()
    }

    /// Every script `install` runs, in order, with the root one built from the real dry-run fixture.
    fn all_scripts() -> Vec<(&'static str, String)> {
        let missing = include_str!("fixtures/playwright-1.65.1-install-deps-missing.txt");
        let Deps::Missing(names) = apt::parse_dry_run(missing).unwrap() else {
            panic!()
        };
        vec![
            ("node_present", node_present_script()),
            ("node_install", node_install_script()),
            ("mkdir", mkdir_script()),
            ("write", write_file_script("runner.mjs")),
            ("npm_ci", npm_ci_script()),
            ("download", browsers_download_script()),
            ("dry_run", deps_dry_run_script()),
            ("root", apt::root_script(&names).unwrap()),
            ("apt_update", apt::update_script()),
            ("status", status_script()),
        ]
    }

    // Playwright is npm code: nothing it runs may be root. The only script that uses sudo for
    // anything but "become the crew user" is the apt-get one atlas builds itself; every other
    // `sudo` is `sudo -u "$u"`, and no `npm`, `npx`, `node` or `playwright` is ever the program root runs.
    #[test]
    fn root_runs_nothing_but_apt_get() {
        for (name, s) in all_scripts() {
            // The index refresh before the dry run: fixed text, apt-get and nothing else.
            if name == "apt_update" {
                assert_eq!(s, "sudo apt-get -o DPkg::Lock::Timeout=600 update");
                continue;
            }
            if name == "root" {
                assert!(
                    s.starts_with(
                        "sudo apt-get -o DPkg::Lock::Timeout=600 update && sudo apt-get -o DPkg::Lock::Timeout=600 install -y --no-install-recommends "
                    ),
                    "{s}"
                );
                for prog in [
                    "npm",
                    "npx",
                    "node",
                    "playwright",
                    "sh ",
                    "bash",
                    "env",
                    "curl",
                    "tee",
                ] {
                    assert!(
                        !s.contains(prog),
                        "root script mentions {prog}: {}",
                        &s[..200]
                    );
                }
                continue;
            }
            // Strip the helper that is `sudo -u "$u" env … "$@"`, then no bare sudo may be left.
            assert_eq!(
                count(&s, "sudo "),
                count(&s, "sudo -u \"$u\" "),
                "{name} has a sudo that is not 'sudo -u \"$u\"': {s}"
            );
            assert!(
                !s.contains("--with-deps"),
                "{name}: --with-deps runs apt as root through npm"
            );
            assert!(
                !s.contains("install-deps ") || s.contains("--dry-run"),
                "{name}: install-deps without --dry-run"
            );
        }
    }

    // The package comes from the lock: `npm ci`, never `npm install` (which would resolve afresh and
    // rewrite the lock), and `npx --no-install` so a missing package is an error, not a download of
    // whatever the registry has under that name.
    #[test]
    fn the_lock_is_used_npm_ci_never_install() {
        assert!(npm_ci_script().contains("\"$n/npm\" ci "));
        for (name, s) in all_scripts() {
            assert!(!s.contains("npm install"), "{name}: {s}");
            assert!(
                !s.contains("npx -y"),
                "{name}: npx -y fetches whatever it is told"
            );
            assert!(
                !s.contains("playwright@"),
                "{name}: no version spelled in a script"
            );
            // The runtime's own npm and npx, by path: a bare `npm` is whatever the server's PATH has.
            if s.contains("npx") {
                assert!(s.contains("\"$n/npx\" --no-install"), "{name}");
            }
            for bare in [
                " npm ", " npx ", " node ", "&& node", "as npm", "as npx", "as node",
            ] {
                assert!(!s.contains(bare), "{name} runs a bare `{bare}`: {s}");
            }
        }
        // And the lock is written before it is used.
        let install = include_str!("browsers.rs");
        let (lock, ci) = (
            install.find("(\"package-lock.json\"").unwrap(),
            install.find("npm_ci_script()).await").unwrap(),
        );
        assert!(lock < ci, "package-lock.json is written before npm ci");
    }

    // The pin is one constant in Rust: package.json and the status check, no install script spells it.
    #[test]
    fn the_pinned_version_is_in_package_json_and_status_only() {
        assert_eq!(count(&package_json(), PLAYWRIGHT_VERSION), 1);
        for (name, s) in all_scripts() {
            let want = usize::from(name == "status") * 2;
            assert_eq!(count(&s, PLAYWRIGHT_VERSION), want, "{name}");
        }
    }

    // Browsers live inside the capture runtime, where hostd looks (`PLAYWRIGHT_BROWSERS_PATH` of the runner is
    // `<capture dir>/browsers`), readable by other users. The `chmod` runs as the crew user, who owns the files: as the admin
    // that ssh signed in as it is refused ("Operation not permitted") and the install fails (found by the real e2e, #948).
    #[test]
    fn browsers_go_to_the_capture_runtime_hostd_uses_and_are_world_readable() {
        let dl = browsers_download_script();
        assert!(dl.contains(&format!("d={CAPTURE_DIR};")));
        assert!(dl.contains("PLAYWRIGHT_BROWSERS_PATH=\"$d/browsers\""));
        assert!(dl.contains("&& as chmod -R a+rX \"$d/browsers\""));
        // The package is read by the crewmates' browsers too.
        assert!(npm_ci_script().contains("&& as chmod -R a+rX \"$d/node_modules\""));
    }

    // #693: the runner runs as the crewmate, which cannot enter the crew home: the runtime is outside it, owned by the crew
    // user (who installs and updates it) and readable by all. The one root step is `install -d`, and a runtime from before
    // is copied over before the old one is removed, only when the new place has no runner yet.
    #[test]
    fn the_capture_runtime_is_outside_the_crew_home_and_a_runtime_in_it_is_moved_not_lost() {
        assert!(!CAPTURE_DIR.starts_with("/var/lib/"), "{CAPTURE_DIR}");
        let sh = capture_root_script();
        assert!(
            sh.contains("install -d -m 0755 -o \"$u\" -g \"$u\" \"$d\""),
            "{sh}"
        );
        let cp = sh
            .find("sudo -u \"$u\" cp -a \"$old/.\" \"$d/\"")
            .expect(&sh);
        let rm = sh.find("sudo -u \"$u\" rm -rf \"$old\"").expect(&sh);
        // Root runs `install -d` and nothing else: every other sudo of the script is `sudo -u`.
        assert_eq!(
            sh.matches("sudo ").count(),
            sh.matches("sudo -u \"$u\" ").count() + 1,
            "{sh}"
        );
        assert!(
            cp < rm && sh[cp..rm].contains("&&"),
            "the old tree goes only after the copy worked: {sh}"
        );
        assert!(
            sh.contains("[ ! -e \"$d/runner.mjs\" ]"),
            "never over a runtime that is there: {sh}"
        );
        // Nothing of npm or Playwright runs as root here.
        for prog in ["npm", "npx", "node", "playwright"] {
            assert!(!sh.contains(prog), "{prog} in {sh}");
        }
    }

    // The crew user is asked of the host (a server installed as atlas-bot keeps that user), never
    // assumed.
    #[test]
    fn every_script_resolves_the_crew_user_on_the_host() {
        for (name, s) in all_scripts() {
            if matches!(name, "root" | "apt_update") {
                continue;
            }
            assert!(s.starts_with(&format!("u=$({WHICH_USER});")), "{name}: {s}");
        }
    }

    // Safe to run twice: directories are `mkdir -p`, files are rewritten by `cat >`, `npm ci` starts
    // from a clean node_modules, `playwright install` skips what is downloaded, `apt-get install` of
    // installed packages is a no-op. Nothing appends, nothing deletes.
    #[test]
    fn install_is_idempotent_nothing_appends_or_deletes() {
        let all: String = all_scripts()
            .into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(mkdir_script().contains("mkdir -p"));
        assert!(!all.contains(">>"), "appends are not idempotent");
        // The Node.js download removes its own scratch folder and the tree it replaced, nothing else.
        for (at, _) in all.match_indices("rm ") {
            let rest = &all[at..];
            assert!(
                rest.starts_with("rm -rf \"$t\"")
                    || rest.starts_with("rm -rf \"$1\"/.node-* \"$1\"/node.old"),
                "install deletes something that is not its own scratch: {}",
                &rest[..rest.len().min(80)]
            );
        }
        assert!(!all.contains("--force"));
    }

    // Status says one line per missing piece (node, npm, runner, package, version, each engine,
    // each engine's libraries) and exits non-zero when any is missing.
    #[test]
    fn status_reports_each_missing_piece_on_its_own_line() {
        let s = status_script();
        for piece in [
            "node: Node.js v",
            "runner: missing",
            "detectors: missing",
            "playwright: package missing",
            "browsers: $e missing",
            "deps: $e does not start",
        ] {
            assert!(s.contains(piece), "status never says '{piece}'");
        }
        assert!(s.contains(&format!("atlas wants {PLAYWRIGHT_VERSION}")));
        assert!(
            s.contains(&format!("atlas wants v{NODE_VERSION}")),
            "the pinned Node is part of status"
        );
        assert!(s.ends_with("exit $miss"));
        // The launch probe only runs when everything else is there: it would only repeat the news.
        assert!(s.contains("if [ $miss = 0 ]"));
    }

    // `atlas crew update` refreshes the capture runner of a server that already has the browsers
    // (hostd now asks the runner for the detectors, and an old runner writes no findings). It writes
    // exactly the two files the runner is made of, with the same script install uses, and touches
    // neither the package, its lock, npm nor the browsers.
    #[test]
    fn the_refresh_rewrites_the_runner_and_the_detectors_and_nothing_else() {
        let files = refresh_files();
        let names: Vec<_> = files.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["runner.mjs", "detectors.mjs"]);
        assert_eq!(files[0].1, RUNNER_MJS);
        assert_eq!(files[1].1, DETECTORS_MJS);
        // Install writes these same two, from the same list, plus the package and its lock.
        let installed: Vec<_> = capture_files().iter().map(|(n, _)| *n).collect();
        assert_eq!(
            installed,
            [
                "package.json",
                "package-lock.json",
                "runner.mjs",
                "detectors.mjs"
            ]
        );
        for (n, text) in &files {
            assert!(capture_files().iter().any(|(m, t)| m == n && t == text));
        }
    }

    // No root, no npm, no download, no delete: the refresh is `capture_present_script` (a `test -f`)
    // and `write_file_script` per file, which is `sudo -u "$u" … cat >`.
    #[test]
    fn the_refresh_scripts_run_nothing_as_root_and_install_nothing() {
        let mut scripts = vec![("present", capture_present_script())];
        for (n, _) in refresh_files() {
            scripts.push(("write", write_file_script(n)));
        }
        for (name, s) in scripts {
            assert!(s.starts_with(&format!("u=$({WHICH_USER});")), "{name}: {s}");
            assert_eq!(
                count(&s, "sudo "),
                count(&s, "sudo -u \"$u\" "),
                "{name}: {s}"
            );
            for bad in [
                "npm",
                "npx",
                "playwright install",
                "apt-get",
                "rm ",
                "mkdir",
                ">>",
            ] {
                assert!(!s.contains(bad), "{name} contains {bad}: {s}");
            }
        }
    }

    // On a real shell against a temp "server": with the capture dir present an old runner is
    // replaced by this atlas's two files; without it nothing is written, not even the directory.
    #[cfg(unix)]
    #[test]
    fn the_refresh_replaces_an_old_runner_and_leaves_a_server_without_capture_alone() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        let cap = tmp.path().join("cap");
        std::fs::create_dir_all(&bin).unwrap();
        for (name, body) in [
            ("sudo", "[ \"$1\" = -u ] && shift && shift; exec \"$@\""),
            ("id", "exit 0"),
        ] {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let sh = |script: &str, stdin: Option<&str>| {
            use std::io::Write;
            let script = script.replace(CAPTURE_DIR, &cap.to_string_lossy());
            let mut c = std::process::Command::new("/bin/sh")
                .args(["-c", &script])
                .env("PATH", &path)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin
                .take()
                .unwrap()
                .write_all(stdin.unwrap_or("").as_bytes())
                .unwrap();
            c.wait_with_output().unwrap()
        };

        // No capture dir: the probe says so and the caller writes nothing.
        assert!(!sh(&capture_present_script(), None).status.success());
        assert!(!cap.exists());

        // An old install: a runner from before the detectors, a package, a lock, a browsers dir.
        std::fs::create_dir_all(cap.join("browsers")).unwrap();
        std::fs::write(cap.join("runner.mjs"), "// old runner").unwrap();
        std::fs::write(cap.join("package.json"), "{\"old\":true}").unwrap();
        assert!(sh(&capture_present_script(), None).status.success());
        for (n, text) in refresh_files() {
            let o = sh(&write_file_script(n), Some(&text));
            assert!(
                o.status.success(),
                "{n}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
        assert_eq!(
            std::fs::read_to_string(cap.join("runner.mjs")).unwrap(),
            RUNNER_MJS
        );
        assert_eq!(
            std::fs::read_to_string(cap.join("detectors.mjs")).unwrap(),
            DETECTORS_MJS
        );
        assert_eq!(
            std::fs::read_to_string(cap.join("package.json")).unwrap(),
            "{\"old\":true}",
            "the package is not the refresh's: it is moved with npm ci by install"
        );
        assert!(cap.join("browsers").is_dir());
    }

    // The scripts are real shell: `sh -n` parses them. They run on a Linux crew host, never on Windows, whose stock
    // PATH has no `sh` (#260); Linux and macOS CI parse them.
    #[cfg(unix)]
    #[test]
    fn every_script_parses_as_shell() {
        for (name, s) in all_scripts() {
            let out = std::process::Command::new("sh")
                .args(["-n", "-c", &s])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// A fake server for the real [`node_install_script`]: stubs for what the machine does not have (`sudo`, `id`, `uname`,
    /// `df`, `curl`, `sha256sum`) in front of symlinks to the real basic tools, a `PATH` of nothing else (so a real `curl` or a
    /// `node` of this machine is never seen), the capture dir in a temp folder, and a tarball shaped like nodejs.org's.
    #[cfg(unix)]
    struct NodeHost {
        tmp: tempfile::TempDir,
        extra: std::collections::BTreeMap<String, String>,
    }

    #[cfg(unix)]
    impl NodeHost {
        const TOOLS: [&'static str; 19] = [
            "sh", "env", "cat", "tr", "cut", "tail", "head", "rm", "mkdir", "mv", "chmod", "tar",
            "ls", "grep", "sed", "gzip", "dirname", "shasum", "cp",
        ];

        fn new() -> Self {
            use std::os::unix::fs::PermissionsExt;
            let tmp = tempfile::tempdir().unwrap();
            let (stubs, tools) = (tmp.path().join("stubs"), tmp.path().join("tools"));
            std::fs::create_dir_all(&stubs).unwrap();
            std::fs::create_dir_all(&tools).unwrap();
            let stub = |name: &str, body: &str| {
                let p = stubs.join(name);
                std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            for t in Self::TOOLS {
                if let Some(real) = ["/usr/bin", "/bin"]
                    .iter()
                    .map(|d| std::path::Path::new(d).join(t))
                    .find(|p| p.exists())
                {
                    std::os::unix::fs::symlink(real, tools.join(t)).unwrap();
                }
            }
            // `sudo -u <user> env PATH=<pinned> VAR=.. cmd` runs `cmd` with the pinned PATH, behind the stubs.
            stub(
                "sudo",
                "shift; shift; [ \"$1\" = env ] && shift; p=${1#PATH=}; shift; exec env \"PATH=$STUBS:$p\" \"$@\"",
            );
            stub("id", "exit 0");
            stub(
                "uname",
                "case \"$1\" in -s) echo Linux;; -m) echo \"${FAKE_ARCH:-x86_64}\";; esac",
            );
            stub(
                "df",
                "echo 'Filesystem 1024-blocks Used Available Capacity Mounted on'; echo \"x 1 1 ${FAKE_FREE_KB:-9000000} 1% /\"",
            );
            // The download: the tarball of the test, and a log of what was asked.
            stub(
                "curl",
                "echo \"curl $*\" >> \"$LOG\"; [ -z \"$FAKE_CURL_FAIL\" ] || { echo \"curl: (6) Could not resolve host: nodejs.org\" >&2; exit 6; }; \
                 while [ $# -gt 0 ]; do [ \"$1\" = -o ] && out=$2; shift; done; cp \"$TARBALL\" \"$out\"",
            );
            // Linux has `sha256sum`; the test machine may have `shasum` only. `FAKE_SHA` stands in for a tarball of the
            // pinned digest (the real file is 58 MB and its digest is the point of the pin).
            stub(
                "sha256sum",
                "if [ -n \"$FAKE_SHA\" ]; then echo \"$FAKE_SHA  $1\"; else shasum -a 256 \"$1\"; fi",
            );
            let mut h = Self {
                tmp,
                extra: Default::default(),
            };
            h.set("STUBS", &stubs.to_string_lossy());
            h.set("LOG", &h.tmp.path().join("log").to_string_lossy());
            let tarball = h.tmp.path().join("node.tgz");
            h.make_tarball(&tarball, "x64", "echo v24.24.0");
            h.set("TARBALL", &tarball.to_string_lossy());
            h
        }

        fn set(&mut self, k: &str, v: &str) {
            self.extra.insert(k.into(), v.into());
        }

        fn cap(&self) -> std::path::PathBuf {
            self.tmp.path().join("cap")
        }

        /// What nodejs.org ships: `node-v<version>-linux-<arch>/bin/{node,npm}` in a gzipped tar.
        fn make_tarball(&self, to: &std::path::Path, arch: &str, node_body: &str) {
            use std::os::unix::fs::PermissionsExt;
            let src = self.tmp.path().join(format!("src-{arch}"));
            let bin = src.join(format!("node-v{NODE_VERSION}-linux-{arch}/bin"));
            std::fs::create_dir_all(&bin).unwrap();
            for (n, body) in [("node", node_body), ("npm", "echo 11.0.0")] {
                std::fs::write(bin.join(n), format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(bin.join(n), std::fs::Permissions::from_mode(0o700))
                    .unwrap();
            }
            let st = std::process::Command::new("tar")
                .arg("-czf")
                .arg(to)
                .arg("-C")
                .arg(&src)
                .arg(format!("node-v{NODE_VERSION}-linux-{arch}"))
                .status()
                .unwrap();
            assert!(st.success());
        }

        /// Run `script` (the capture dir swapped for the temp one) with only the stubs and basic tools on `PATH`.
        fn run(&self, script: &str) -> std::process::Output {
            let tools = self.tmp.path().join("tools");
            let stubs = self.tmp.path().join("stubs");
            std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(script.replace(CAPTURE_DIR, &self.cap().to_string_lossy()))
                .env_clear()
                .env("PATH", format!("{}:{}", stubs.display(), tools.display()))
                .envs(&self.extra)
                .output()
                .unwrap()
        }

        fn install(&self) -> (Option<i32>, String, String) {
            std::fs::create_dir_all(self.cap()).unwrap();
            let o = self.run(&node_install_script());
            (
                o.status.code(),
                String::from_utf8_lossy(&o.stdout).trim().to_string(),
                String::from_utf8_lossy(&o.stderr).trim().to_string(),
            )
        }

        /// A Node already in the runtime that answers `body` (an older pin, or one somebody put there).
        fn put_node(&self, body: &str) {
            use std::os::unix::fs::PermissionsExt;
            let p = self.cap().join("node/bin/node");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn downloads(&self) -> usize {
            std::fs::read_to_string(self.tmp.path().join("log"))
                .unwrap_or_default()
                .lines()
                .count()
        }

        fn node_version(&self) -> Option<String> {
            let o = std::process::Command::new(self.cap().join("node/bin/node"))
                .arg("--version")
                .output()
                .ok()?;
            Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
        }

        fn scratch_left(&self) -> Vec<String> {
            std::fs::read_dir(self.cap())
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(".node-") || n == "node.old")
                .collect()
        }
    }

    // The heart of the fix: the capture runtime brings its own Node.js, whatever the server has. A fresh runtime downloads the
    // pinned version for the CPU, checks the pinned digest, unpacks it into `<capture>/node/`, and leaves nothing behind;
    // run again it downloads nothing; a runtime with an older Node is moved to the pinned one.
    #[cfg(unix)]
    #[test]
    fn the_pinned_node_is_installed_once_and_an_older_one_is_replaced() {
        let mut h = NodeHost::new();
        h.set("FAKE_SHA", NODE_SHA256_X64);
        let (code, out, err) = h.install();
        assert_eq!(code, Some(0), "{out} {err}");
        assert_eq!(h.node_version().as_deref(), Some("v24.24.0"));
        assert_eq!(h.downloads(), 1);
        let log = std::fs::read_to_string(h.tmp.path().join("log")).unwrap();
        assert!(
            log.contains("https://nodejs.org/dist/v24.24.0/node-v24.24.0-linux-x64.tar.gz"),
            "{log}"
        );
        assert!(h.scratch_left().is_empty(), "{:?}", h.scratch_left());
        // Everyone can run it: a crewmate is not the crew user.
        let mode = |p: &str| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(h.cap().join(p))
                .unwrap()
                .permissions()
                .mode()
                & 0o005
        };
        assert_eq!((mode("node/bin/node"), mode("node")), (0o005, 0o005));

        // Run again: the same Node is there, nothing is downloaded.
        let (code, out, _) = h.install();
        assert_eq!(code, Some(0));
        assert!(out.contains("already in"), "{out}");
        assert_eq!(h.downloads(), 1, "a second run downloaded again");
        // `node_present_script` says the same thing `update` asks.
        assert!(h.run(&node_present_script()).status.success());

        // A runtime with some other Node (an older pin, or a Node somebody put there) is replaced.
        h.put_node("echo v18.19.1");
        assert!(!h.run(&node_present_script()).status.success());
        let (code, out, err) = h.install();
        assert_eq!(code, Some(0), "{out} {err}");
        assert_eq!(h.node_version().as_deref(), Some("v24.24.0"));
        assert_eq!(h.downloads(), 2);
        assert!(h.scratch_left().is_empty(), "{:?}", h.scratch_left());
    }

    // Each CPU gets its own build and its own pinned digest: arm64 asks for the arm64 tarball and is checked against the arm64
    // digest, so the x64 digest on an arm64 server is a mismatch, not a pass.
    #[cfg(unix)]
    #[test]
    fn each_cpu_downloads_its_own_build_and_is_checked_against_its_own_digest() {
        let mut h = NodeHost::new();
        h.set("FAKE_ARCH", "aarch64");
        let arm = h.tmp.path().join("arm.tgz");
        h.make_tarball(&arm, "arm64", "echo v24.24.0");
        h.set("TARBALL", &arm.to_string_lossy());
        h.set("FAKE_SHA", NODE_SHA256_ARM64);
        let (code, out, err) = h.install();
        assert_eq!(code, Some(0), "{out} {err}");
        let log = std::fs::read_to_string(h.tmp.path().join("log")).unwrap();
        assert!(log.contains("node-v24.24.0-linux-arm64.tar.gz"), "{log}");

        let mut h = NodeHost::new();
        h.set("FAKE_ARCH", "arm64");
        let arm = h.tmp.path().join("arm.tgz");
        h.make_tarball(&arm, "arm64", "echo v24.24.0");
        h.set("TARBALL", &arm.to_string_lossy());
        h.set("FAKE_SHA", NODE_SHA256_X64);
        let (code, out, _) = h.install();
        assert_eq!(code, Some(NODE_CHECKSUM));
        assert_eq!(out, format!("{NODE_SHA256_ARM64} {NODE_SHA256_X64}"));
        assert!(h.node_version().is_none());
    }

    // A file that is not the pinned one is never unpacked, never run and never moved in: the old Node stays.
    #[cfg(unix)]
    #[test]
    fn a_download_that_is_not_the_pinned_file_changes_nothing() {
        let h = NodeHost::new();
        std::fs::create_dir_all(h.cap().join("node/bin")).unwrap();
        h.put_node("echo v22.1.0");
        // No FAKE_SHA: the real digest of the test tarball, which is not the pinned one.
        let (code, out, _) = h.install();
        assert_eq!(code, Some(NODE_CHECKSUM));
        let (want, got) = out.split_once(' ').unwrap();
        assert_eq!(want, NODE_SHA256_X64);
        assert_eq!(got.len(), 64);
        assert_ne!(got, want);
        assert_eq!(h.node_version().as_deref(), Some("v22.1.0"));
        assert!(h.scratch_left().is_empty(), "{:?}", h.scratch_left());
    }

    // Each way the install can fail has its own exit code (which the message is chosen by) and leaves the server as it was.
    #[cfg(unix)]
    #[test]
    fn a_node_install_that_cannot_finish_says_why_and_leaves_what_was_there() {
        // A CPU nodejs.org has no build for.
        let mut h = NodeHost::new();
        h.set("FAKE_ARCH", "riscv64");
        let (code, out, _) = h.install();
        assert_eq!((code, out.as_str()), (Some(NODE_ARCH), "Linux riscv64"));
        assert_eq!(h.downloads(), 0);

        // Too little room: before anything is downloaded, with the numbers.
        let mut h = NodeHost::new();
        h.set("FAKE_FREE_KB", "102400");
        let (code, out, _) = h.install();
        assert_eq!(code, Some(DISK));
        assert_eq!(out, format!("100 {}", h.cap().display()));
        assert_eq!(h.downloads(), 0);

        // No route to nodejs.org: curl's own words reach the message.
        let mut h = NodeHost::new();
        h.set("FAKE_CURL_FAIL", "1");
        let (code, _, err) = h.install();
        assert_eq!(code, Some(NODE_DOWNLOAD));
        assert!(err.contains("Could not resolve host: nodejs.org"), "{err}");
        assert!(h.scratch_left().is_empty());

        // Neither curl nor wget.
        let h = NodeHost::new();
        std::fs::remove_file(h.tmp.path().join("stubs/curl")).unwrap();
        let (code, _, _) = h.install();
        assert_eq!(code, Some(NODE_NO_DOWNLOADER));
        assert!(h.scratch_left().is_empty());

        // The right file for a machine whose glibc is too old for it: it unpacks and does not start. The Node that was there stays.
        let mut h = NodeHost::new();
        h.set("FAKE_SHA", NODE_SHA256_X64);
        let bad = h.tmp.path().join("bad.tgz");
        h.make_tarball(
            &bad,
            "x64",
            "echo \"node: /lib/x86_64-linux-gnu/libc.so.6: version \\`GLIBC_2.28' not found\" >&2; exit 1",
        );
        h.set("TARBALL", &bad.to_string_lossy());
        std::fs::create_dir_all(h.cap().join("node/bin")).unwrap();
        h.put_node("echo v18.19.1");
        let (code, out, _) = h.install();
        assert_eq!(code, Some(NODE_WONT_RUN));
        assert!(out.contains("GLIBC_2.28"), "{out}");
        assert_eq!(h.node_version().as_deref(), Some("v18.19.1"));
        assert!(h.scratch_left().is_empty());
    }

    // An install killed in the middle of the download leaves a scratch folder (and maybe a `node.old` the kill cut off): the next run clears
    // them and finishes.
    #[cfg(unix)]
    #[test]
    fn an_install_killed_half_way_is_finished_by_the_next_run() {
        let mut h = NodeHost::new();
        h.set("FAKE_SHA", NODE_SHA256_X64);
        std::fs::create_dir_all(h.cap().join(".node-4242")).unwrap();
        std::fs::write(h.cap().join(".node-4242/node.tgz"), "half").unwrap();
        std::fs::create_dir_all(h.cap().join("node.old/bin")).unwrap();
        let (code, out, err) = h.install();
        assert_eq!(code, Some(0), "{out} {err}");
        assert_eq!(h.node_version().as_deref(), Some("v24.24.0"));
        assert!(h.scratch_left().is_empty(), "{:?}", h.scratch_left());
    }

    // The messages: each failure names the server, says the cause in the server's own words and ends with the command to run
    // next; the download ones name the host a firewall must open. (English or pt-BR: the substrings below are not translated.)
    #[test]
    fn every_node_failure_names_the_target_the_host_and_the_next_command() {
        let out = |code: i32, stdout: &str, stderr: &str| Output {
            code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        let next = "atlas crew browsers install me@srv";
        let cases = [
            (out(NODE_ARCH, "Linux riscv64", ""), "riscv64"),
            (out(NODE_NO_DOWNLOADER, "", ""), "curl"),
            (
                out(DISK, "100 /usr/local/lib/atlas-crew/capture", ""),
                "100",
            ),
            (
                out(NODE_DOWNLOAD, "", "curl: (6) Could not resolve host"),
                "Could not resolve host",
            ),
            (out(NODE_CHECKSUM, "aaaa bbbb", ""), "bbbb"),
            (out(NODE_WONT_RUN, "GLIBC_2.28 not found", ""), "GLIBC_2.28"),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for (o, detail) in cases {
            let msg = node_failure(&o, "me@srv").to_string();
            assert!(msg.contains("me@srv"), "{msg}");
            assert!(msg.contains(detail), "{msg}");
            assert!(seen.insert(msg.clone()), "two failures say the same: {msg}");
            if o.code == NODE_DOWNLOAD || o.code == NODE_CHECKSUM {
                assert!(msg.contains(NODE_HOST), "{msg}");
            }
            if o.code != NODE_ARCH {
                assert!(msg.contains(next), "no next command in: {msg}");
            }
        }
        // The two downloads Playwright and npm make name their hosts too.
        let o = out(1, "", "getaddrinfo ENOTFOUND");
        for (what, host) in [
            (Failed::NpmCi, NPM_HOST),
            (Failed::PlaywrightInstall, BROWSERS_HOST),
        ] {
            let msg = fail(what, "me@srv", &o).to_string();
            assert!(msg.contains(host) && msg.contains(next), "{msg}");
        }
        // An apt that waited for the lock for ten minutes says so, not just "failed".
        let o = out(
            100,
            "",
            "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 812 (unattended-upgr)",
        );
        let msg = fail(Failed::AptInstall, "me@srv", &o).to_string();
        assert!(
            msg.contains("unattended-upgr") && msg.contains(next),
            "{msg}"
        );
    }

    // Status against a host that has nothing: `sudo` and the crew user are stubbed so the real
    // script runs unchanged and must name what is missing, one line each.
    #[cfg(unix)]
    #[test]
    fn status_on_an_empty_host_names_what_is_missing() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let stub = |name: &str, body: &str| {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        // `sudo -u <user> cmd…` -> `cmd…`; `id <user>` succeeds so WHICH_USER prints atlas-crew.
        stub("sudo", "shift; shift; exec \"$@\"");
        stub("id", "exit 0");
        let script =
            status_script().replace(CAPTURE_DIR, &tmp.path().join("none").to_string_lossy());
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(1), "{text}");
        assert!(
            text.contains(&format!(
                "node: Node.js v{NODE_VERSION} is not installed in the capture runtime"
            )),
            "{text}"
        );
        assert!(text.contains("runner: missing"), "{text}");
        assert!(text.contains("playwright: package missing"), "{text}");
        assert!(text.contains("browsers: chromium missing"), "{text}");
        assert!(text.contains("browsers: webkit missing"), "{text}");
        assert!(
            !text.contains("deps:"),
            "no launch probe while pieces are missing: {text}"
        );
        // Contract with Atlas Desktop (`parseBrowsersStatus`, `crew_browsers_status`): what the command prints for
        // this real output is committed as a fixture both read. `UPDATE_FIXTURES=1` regenerates it.
        let printed = status_report("ubuntu@srv", out.status.code(), &text).unwrap();
        check_fixture("browsers-status-missing.txt", &printed);
        check_fixture(
            "browsers-status-ready.txt",
            &status_report("ubuntu@srv", Some(0), "").unwrap(),
        );
    }

    #[cfg(unix)]
    fn check_fixture(name: &str, fresh: &str) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/commands/crew/fixtures")
            .join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, fresh).unwrap();
        }
        let committed = std::fs::read_to_string(&path)
            .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it");
        assert_eq!(
            committed, fresh,
            "stale fixture {name}: re-run with UPDATE_FIXTURES=1"
        );
    }

    // The text the command prints is a pure function of the host's answer: pieces missing (one line each),
    // all there, and a failure that is not "missing" (nothing on stdout).
    #[test]
    fn status_report_says_what_the_command_prints() {
        assert_eq!(
            status_report("h", Some(1), "node: missing (x)\nrunner: missing\n").unwrap(),
            "\x1b[31m✗\x1b[0m node: missing (x)\n\x1b[31m✗\x1b[0m runner: missing\n"
        );
        assert!(
            status_report("h", Some(0), "")
                .unwrap()
                .contains(&atlas_i18n::t_in!(
                    "en",
                    "cmd_crew_browsers_capture_ready",
                    target = "h",
                    version = "1.65.1"
                ))
        );
        assert!(status_report("h", Some(1), "").is_err());
        assert!(status_report("h", Some(255), "").is_err());
    }

    /// Run the install scripts for real (node, npm, `npm ci` from the embedded lock against the
    /// registry, the cached browsers linked in for the download) against a temp "server", with
    /// `sudo` and `id` stubbed to run unprivileged, then ask `status`: it must say nothing is
    /// missing, and say what is missing again once a browser is taken away. Skips, printing why,
    /// where node, npm, the network or a Playwright browsers cache is absent.
    #[cfg(unix)]
    #[test]
    fn the_install_scripts_leave_a_host_that_status_calls_ready() {
        use std::os::unix::fs::PermissionsExt;
        let skip = |why: &str| {
            eprintln!("SKIP the_install_scripts_leave_a_host_that_status_calls_ready: {why}")
        };
        let have = |t: &str| {
            std::process::Command::new(t)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        };
        if !have("node") || !have("npm") {
            return skip("node or npm is not installed");
        }
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        // The cache stands in for the download of BOTH browsers `status` asks for: a cache that holds only
        // one (a machine where Playwright fetched webkit alone) would make status rightly say the other is
        // missing, which is the machine, not the scripts.
        let has = |dir: &std::path::Path, engine: &str| {
            std::fs::read_dir(dir).is_ok_and(|rd| {
                rd.flatten()
                    .any(|e| e.file_name().to_string_lossy().starts_with(engine))
            })
        };
        let Some(cache) = [
            home.join("Library/Caches/ms-playwright"),
            home.join(".cache/ms-playwright"),
        ]
        .into_iter()
        .find(|p| has(p, "chromium") && has(p, "webkit")) else {
            return skip(
                "no Playwright browsers cache with both chromium and webkit to stand in for the download",
            );
        };
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        let cap = tmp.path().join("cap");
        std::fs::create_dir_all(&bin).unwrap();
        let stub = |name: &str, body: &str| {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        stub("sudo", "[ \"$1\" = -u ] && shift && shift; exec \"$@\"");
        stub("id", "exit 0");
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let sh = |script: &str, stdin: Option<&str>| {
            use std::io::Write;
            let script = script.replace(CAPTURE_DIR, &cap.to_string_lossy());
            let mut c = std::process::Command::new("/bin/sh")
                .args(["-c", &script])
                .env("PATH", &path)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            if let Some(s) = stdin {
                c.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
            }
            c.wait_with_output().unwrap()
        };
        let ok = |o: &std::process::Output, what: &str| {
            assert!(
                o.status.success(),
                "{what}: {}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
        };

        // The runtime's Node is a download of a Linux binary, which a test machine cannot run: this machine's node and npm
        // stand in for it (`node --version` answers the pin), where the runtime's own are, so every script reaches them by
        // that path or fails.
        let which = |t: &str| {
            let o = std::process::Command::new("sh")
                .args(["-c", &format!("command -v {t}")])
                .output()
                .unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        let (real_node, real_npm) = (which("node"), which("npm"));
        let major: u32 = std::process::Command::new(&real_node)
            .arg("--version")
            .output()
            .ok()
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .trim_start_matches('v')
                    .split('.')
                    .next()
                    .and_then(|m| m.parse().ok())
            })
            .unwrap_or(0);
        if major < 20 {
            return skip("this machine's node is older than 20, which playwright needs");
        }
        std::fs::create_dir_all(cap.join("node/bin")).unwrap();
        for (name, body) in [
            (
                "node",
                format!(
                    "[ \"$1\" = --version ] && {{ echo v{NODE_VERSION}; exit 0; }}\nexec {real_node} \"$@\""
                ),
            ),
            ("npm", format!("exec {real_npm} \"$@\"")),
            ("npx", format!("exec {} \"$@\"", which("npx"))),
        ] {
            let p = cap.join("node/bin").join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(sh(&node_present_script(), None).status.success());
        // Twice: the second run must change nothing and still succeed.
        for _ in 0..2 {
            ok(&sh(&mkdir_script(), None), "mkdir");
            for (file, text) in [
                ("package.json", package_json()),
                ("package-lock.json", PACKAGE_LOCK.to_string()),
                ("runner.mjs", RUNNER_MJS.to_string()),
                ("detectors.mjs", DETECTORS_MJS.to_string()),
            ] {
                ok(&sh(&write_file_script(file), Some(&text)), file);
            }
            let npm = sh(&npm_ci_script(), None);
            if !npm.status.success() {
                return skip(&format!(
                    "npm ci failed (no network?): {}",
                    String::from_utf8_lossy(&npm.stderr).trim()
                ));
            }
        }
        assert_eq!(
            std::fs::read_to_string(cap.join("runner.mjs")).unwrap(),
            RUNNER_MJS
        );
        assert_eq!(
            std::fs::read_to_string(cap.join("detectors.mjs")).unwrap(),
            DETECTORS_MJS,
            "the runner imports it: without the file the whole capture dies at load"
        );
        // The lock was honoured: the installed package is exactly the pin.
        let pkg =
            std::fs::read_to_string(cap.join("node_modules/playwright/package.json")).unwrap();
        assert!(
            pkg.contains(&format!("\"version\": \"{PLAYWRIGHT_VERSION}\"")),
            "{pkg}"
        );

        // The download is replaced by the cache.
        for e in std::fs::read_dir(&cache).unwrap().flatten() {
            let n = e.file_name();
            let n = n.to_string_lossy();
            if n.starts_with("chromium") || n.starts_with("webkit") {
                let _ = std::os::unix::fs::symlink(e.path(), cap.join("browsers").join(&*n));
            }
        }
        let st = sh(&status_script(), None);
        let text = String::from_utf8_lossy(&st.stdout);
        if text.contains("does not start") && text.contains("Executable doesn't exist") {
            return skip(&format!(
                "the cache lacks the browsers of playwright {PLAYWRIGHT_VERSION}: {text}"
            ));
        }
        assert!(
            st.status.success() && text.trim().is_empty(),
            "status on an installed host: {text}"
        );

        // The dry run is runnable as the crew user and its output is something atlas can read
        // (on macOS it prints nothing, which is not a shape atlas accepts: that is the point of
        // refusing what it does not know).
        let dry = sh(&deps_dry_run_script(), None);
        assert!(dry.status.success(), "the dry-run script always exits 0");

        // Take webkit away: status says so, in one line.
        for e in std::fs::read_dir(cap.join("browsers")).unwrap().flatten() {
            if e.file_name().to_string_lossy().starts_with("webkit-") {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
        let st = sh(&status_script(), None);
        let text = String::from_utf8_lossy(&st.stdout);
        assert_eq!(st.status.code(), Some(1));
        assert_eq!(text.trim().lines().count(), 1, "{text}");
        assert!(text.contains("browsers: webkit missing"), "{text}");
    }
}
