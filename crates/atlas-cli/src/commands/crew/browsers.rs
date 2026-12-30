//! `atlas crew browsers install|status <ssh-target>`: the browsers behind a crewmate's `capture` tool.
//!
//! A `chrome-headless-shell` of Chrome for Testing (not the distro's), pinned to one version and one sha256 per CPU
//! (`atlas_host::crew::capture::BROWSER`), lives in `/usr/local/lib/atlas-crew/capture/browser/`
//! (`layout::CAPTURE_DIR`) next to the runner script hostd runs **as the crewmate** it captures for: a
//! crewmate cannot enter the crew home, so the runtime is owned by the crew user and readable by everyone
//! (#693). A server that has it in the crew home (`<crew home>/.atlas/capture/`, before #693) is moved by
//! `install`.
//!
//! **Atlas owns the Node.js the runtime runs on**, like it pins the browser: one official LTS binary release
//! (`NODE_VERSION`, from nodejs.org, checked against a sha256 written in the code per CPU) is unpacked into
//! `<capture dir>/node/`, and hostd's runner uses `<capture dir>/node/bin/node` by its absolute path. Nothing depends
//! on the server's `node` (Ubuntu 22.04 has 12, 24.04 has 18, and Bun leaves a `node` shim that is not Node), on its
//! `PATH`, or on which user runs it.
//!
//! **Root runs `apt-get` and nothing downloaded.** Downloads are unpacked and run as the crew user; the packages root
//! installs are lists written here ([`super::apt`]). The scripts are pure functions, pinned by tests;
//! `atlas crew install --browsers` runs the same [`install`], and `atlas crew update` moves a server that has the
//! runtime to the pinned browser ([`refresh`]).

use anyhow::{Result, bail};
use atlas_host::crew::capture::{
    BROWSER, BROWSER_MJS, DETECTORS_MJS, NODE_SHA256_ARM64, NODE_SHA256_X64, NODE_VERSION,
    RUNNER_MJS,
};
use atlas_host::crew::spawn::layout::CAPTURE_DIR;
use atlas_i18n::t;
use clap::{Args, Subcommand};

use crate::commands::AtlasCommand;
use atlas_deploy::remote::{Output, Remote};

use super::apt;
use super::layout::WHICH_USER;
use super::privileged::Priv;

/// Free space (MB) the Node.js download needs in the capture dir's file system: the tarball (60) and the unpacked tree (250).
const NODE_NEED_MB: u32 = 400;
/// Free space (MB) the browser download needs there: the zip (135) and the unpacked tree (300).
const BROWSER_NEED_MB: u32 = 600;

/// Exit codes of [`node_install_script`] and [`browser_install_script`], turned into a message that names the cause and
/// the next command.
const NO_BUILD: i32 = 3;
const NO_DOWNLOADER: i32 = 4;
const DOWNLOAD: i32 = 5;
const CHECKSUM: i32 = 6;
const WONT_RUN: i32 = 7;
const NO_UNZIP: i32 = 8;
const DISK: i32 = 9;

/// Where Node.js is downloaded from, and the host a firewall must let the server reach.
const NODE_HOST: &str = "nodejs.org";
/// Where Chrome for Testing is downloaded from.
const BROWSER_HOST: &str = "storage.googleapis.com";

#[derive(Debug, Args)]
pub struct BrowsersArgs {
    #[command(subcommand)]
    pub command: BrowsersCommands,
}

#[derive(Debug, Subcommand)]
pub enum BrowsersCommands {
    /// Install the pinned browser for the `capture` tool; sudo only for `apt-get install` of its libraries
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
/// ([`CAPTURE_DIR`]), `n` the Node.js bin dir inside it, `as` runs a command as the crew user with a `PATH` of the
/// runtime's Node first and the system's directories after it: nothing from the ssh login's `PATH` (a Bun `node` shim,
/// a `~/.local/bin`).
fn prelude() -> String {
    format!(
        "u=$({WHICH_USER}); d={CAPTURE_DIR}; n=\"$d/node/bin\"; \
         as() {{ sudo -u \"$u\" env PATH=\"$n:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\" \"$@\"; }}; "
    )
}

/// As the crew user: exit 0 when the capture dir has the pinned Node.js (the one `NODE_VERSION` says), 1 otherwise.
/// `install` skips the download when it is there; `update` fetches it where the runtime is and it is not.
pub fn node_present_script() -> String {
    format!(
        "{}[ \"$(as \"$n/node\" --version 2>/dev/null)\" = v{NODE_VERSION} ]",
        prelude()
    )
}

/// Shell that downloads `$url` to `$t/<file>` as the crew user, with what there is; `$t` is removed when it cannot.
fn fetch(file: &str) -> String {
    format!(
        "if command -v curl >/dev/null 2>&1; then \
           as curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 20 -o \"$t/{file}\" \"$url\"; \
         elif command -v wget >/dev/null 2>&1; then \
           as wget -q -T 30 -t 3 -O \"$t/{file}\" \"$url\"; \
         else as rm -rf \"$t\"; exit {NO_DOWNLOADER}; fi \
         || {{ as rm -rf \"$t\"; exit {DOWNLOAD}; }}; \
         got=$(as sha256sum \"$t/{file}\" | cut -d' ' -f1); \
         if [ \"$got\" != \"$sum\" ]; then as rm -rf \"$t\"; echo \"$sum $got\"; exit {CHECKSUM}; fi; "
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
/// reason): [`NO_BUILD`] a CPU or OS nodejs.org has no build for, [`NO_DOWNLOADER`] no `curl` and no `wget`,
/// [`DISK`] too little room, [`DOWNLOAD`] curl or wget failed, [`CHECKSUM`] the file is not the pinned one
/// (stdout: `<pinned> <got>`), [`WONT_RUN`] it unpacked and did not start (an old glibc, a `noexec` mount).
pub fn node_install_script() -> String {
    format!(
        "{prelude}a=; sum=; \
         case \"$(uname -m)\" in x86_64|amd64) a=x64; sum={x64};; aarch64|arm64) a=arm64; sum={arm};; esac; \
         if [ \"$(uname -s)\" != Linux ] || [ -z \"$a\" ]; then echo \"$(uname -s) $(uname -m)\"; exit {NO_BUILD}; fi; \
         v=v{NODE_VERSION}; \
         if {present}; then echo \"Node.js $v is already in $n\"; exit 0; fi; \
         {disk}\
         as sh -c 'rm -rf \"$1\"/.node-* \"$1\"/node.old' _ \"$d\"; \
         t=\"$d/.node-$$\"; as mkdir -p \"$t\" || exit 1; \
         url=https://{NODE_HOST}/dist/v{NODE_VERSION}/node-v{NODE_VERSION}-linux-$a.tar.gz; \
         {fetch}\
         as tar -xzf \"$t/node.tgz\" -C \"$t\" --no-same-owner || {{ as rm -rf \"$t\"; exit 1; }}; \
         new=\"$t/node-$v-linux-$a\"; \
         ran=$(as \"$new/bin/node\" --version 2>&1); \
         if [ \"$ran\" != \"$v\" ]; then as rm -rf \"$t\"; echo \"$ran\"; exit {WONT_RUN}; fi; \
         as chmod -R a+rX \"$new\" \
         && {{ [ ! -e \"$d/node\" ] || as mv \"$d/node\" \"$d/node.old\"; }} \
         && as mv \"$new\" \"$d/node\" \
         && as rm -rf \"$t\" \"$d/node.old\"",
        prelude = prelude(),
        disk = disk_check(NODE_NEED_MB),
        present = "[ \"$(as \"$n/node\" --version 2>/dev/null)\" = \"$v\" ]",
        fetch = fetch("node.tgz"),
        x64 = NODE_SHA256_X64,
        arm = NODE_SHA256_ARM64,
    )
}

/// As the crew user: put the pinned browser into `<capture dir>/browser/`, like [`node_install_script`] does Node:
/// unpacked beside the old one and moved in only when the zip is the pinned one and the browser **runs** (its libraries
/// are there). `browser/version` says which one it is. Its own exit code: [`NO_UNZIP`].
pub fn browser_install_script() -> String {
    format!(
        "{prelude}a=; sum=; \
         case \"$(uname -m)\" in x86_64|amd64) a=linux64; sum={x64};; aarch64|arm64) a=linux-arm64; sum={arm};; esac; \
         if [ \"$(uname -s)\" != Linux ] || [ -z \"$a\" ]; then echo \"$(uname -s) $(uname -m)\"; exit {NO_BUILD}; fi; \
         v={version}; \
         if [ \"$(cat \"$d/browser/version\" 2>/dev/null)\" = \"$v\" ] && as \"$d/browser/chrome-headless-shell\" --version >/dev/null 2>&1; then \
           echo \"the browser is already there: $v\"; exit 0; fi; \
         {disk}\
         command -v unzip >/dev/null 2>&1 || exit {NO_UNZIP}; \
         as sh -c 'rm -rf \"$1\"/.browser-* \"$1\"/browser.old' _ \"$d\"; \
         t=\"$d/.browser-$$\"; as mkdir -p \"$t\" || exit 1; \
         url=https://{BROWSER_HOST}/chrome-for-testing-public/$v/$a/chrome-headless-shell-$a.zip; \
         {fetch}\
         as unzip -q \"$t/browser.zip\" -d \"$t\" || {{ as rm -rf \"$t\"; exit 1; }}; \
         new=\"$t/chrome-headless-shell-$a\"; \
         ran=$(as \"$new/chrome-headless-shell\" --version 2>&1) || {{ as rm -rf \"$t\"; echo \"$ran\"; exit {WONT_RUN}; }}; \
         as sh -c 'echo \"$2\" > \"$1/version\"' _ \"$new\" \"$v\" \
         && as chmod -R a+rX \"$new\" \
         && {{ [ ! -e \"$d/browser\" ] || as mv \"$d/browser\" \"$d/browser.old\"; }} \
         && as mv \"$new\" \"$d/browser\" \
         && as rm -rf \"$t\" \"$d/browser.old\" \
         && echo installed",
        prelude = prelude(),
        version = BROWSER.version,
        disk = disk_check(BROWSER_NEED_MB),
        fetch = fetch("browser.zip"),
        x64 = BROWSER.sha256["linux64"],
        arm = BROWSER.sha256["linux-arm64"],
    )
}

/// As the crew user: remove what a runtime from before `browser/` was made of. Only these four names, only in the
/// capture dir, and only after the new browser and runner are in place.
pub fn remove_old_runtime_script() -> String {
    format!(
        "{}as rm -rf \"$d/node_modules\" \"$d/package.json\" \"$d/package-lock.json\" \"$d/browsers\"",
        prelude()
    )
}

/// As root, the one thing here that is not the crew user's: the capture runtime's directory, owned by the crew user and
/// readable by every crewmate (`install -d`, which also creates `/usr/local/lib/atlas-crew` on a server that has none
/// yet). On a server that has the runtime in the crew home from before #693 that tree is moved here **as the crew user**
/// (`cp -a` and `rm -rf` are `sudo -u`): it is the crew user's own tree and the new directory is its own, so root copies and
/// removes nothing a link in them could point elsewhere. Copied, then the old one removed; a failure between the two leaves
/// both.
pub fn capture_root_script() -> String {
    format!(
        "u=$({WHICH_USER}); d={CAPTURE_DIR}; old=/var/lib/$u/.atlas/capture; \
         sudo install -d -m 0755 -o \"$u\" -g \"$u\" \"$d\" && \
         if [ -f \"$old/runner.mjs\" ] && [ ! -e \"$d/runner.mjs\" ]; then \
           sudo -u \"$u\" cp -a \"$old/.\" \"$d/\" && sudo -u \"$u\" rm -rf \"$old\"; fi"
    )
}

/// Everything a release puts in the capture dir: what [`keep_runtime_shell`] keeps and [`restore_runtime_shell`] puts back.
const RUNTIME: &str = "runner.mjs browser.mjs detectors.mjs browser node node_modules browsers package.json package-lock.json";

/// Shell of the swap that keeps the previous binary (`$u` is the crew user): the runtime that binary captured with is
/// kept beside the new one, in `previous/`, replacing what an earlier update kept. Hard links, so only what the update
/// goes on to replace costs disk: every writer moves a new file into place and never writes into one.
pub(super) fn keep_runtime_shell() -> String {
    format!(
        "d={CAPTURE_DIR}; if [ -f \"$d/runner.mjs\" ]; then \
         sudo -u \"$u\" sh -c 'cd \"$1\" && rm -rf previous.new && mkdir previous.new && \
         for f in {RUNTIME}; do [ ! -e \"$f\" ] || cp -al \"$f\" previous.new/ || exit 1; done && \
         rm -rf previous && mv previous.new previous' _ \"$d\" \
         || {{ echo \"cannot keep the capture runtime for a rollback in $d\" >&2; exit 2; }}; fi"
    )
}

/// What [`restore_runtime_shell`] prints, followed by the pinned browser's version when the restored runtime has one.
pub(super) const RESTORED: &str = "capture: restored";

/// Shell of the rollback (`$u` is the crew user): the runtime kept in `previous/` and the current one change places,
/// like the two binaries, so a second rollback goes forward again. A failure never stops the rollback of the binary.
pub(super) fn restore_runtime_shell() -> String {
    format!(
        "d={CAPTURE_DIR}; if [ -d \"$d/previous\" ]; then \
         sudo -u \"$u\" sh -c 'cd \"$1\" && mkdir previous.new && \
         for f in {RUNTIME}; do [ ! -e \"$f\" ] || mv \"$f\" previous.new/ || exit 1; done && \
         for f in {RUNTIME}; do [ ! -e \"previous/$f\" ] || mv \"previous/$f\" . || exit 1; done && \
         rmdir previous && mv previous.new previous && echo \"{RESTORED} $(cat browser/version 2>/dev/null)\"' _ \"$d\" \
         || echo \"warning: the capture runtime was not restored, run atlas crew browsers install\" >&2; fi"
    )
}

/// As the crew user: the MB that `previous/` costs beyond what it shares with the current runtime.
fn kept_size_script() -> String {
    format!(
        "{}as sh -c 'cd \"$1\" && [ -d previous ] && du -sk $(ls -A | grep -vx previous) previous | tail -n 1 | cut -f1' _ \"$d\"",
        prelude()
    )
}

/// As the crew user: write `file` of the capture dir from stdin (the caller pipes the text; a
/// rewrite of the same text is harmless). `file` is one of our constants, never user input.
pub fn write_file_script(file: &str) -> String {
    format!(
        "{}as sh -c 'cat > \"$1.new\" && mv -f \"$1.new\" \"$1\"' _ \"$d/{file}\"",
        prelude()
    )
}

/// Every file of the capture dir that atlas writes, as `(name, text)`, the runner after what it imports.
pub fn capture_files() -> [(&'static str, &'static str); 3] {
    [
        ("browser.mjs", BROWSER_MJS),
        ("detectors.mjs", DETECTORS_MJS),
        ("runner.mjs", RUNNER_MJS),
    ]
}

/// As the crew user: exit 0 when the capture dir has a runner (browsers were installed here), 1
/// otherwise. `update` refreshes the runner only where there is one.
pub fn capture_present_script() -> String {
    format!("{}as test -f \"$d/runner.mjs\"", prelude())
}

/// What [`refresh`] did on a server that has the capture dir.
#[derive(Default)]
pub struct Refreshed {
    /// The pinned Node.js was not there (a runtime from before atlas owned its Node) and was downloaded now.
    pub node_installed: bool,
    /// Why the runtime was not moved to this atlas's browser and runner: what was there is untouched and keeps serving
    /// until `atlas crew browsers install` is run. The update itself is done, so this is a warning, not a failure of it.
    pub failed: Option<anyhow::Error>,
    /// The disk the runtime kept for a rollback costs, in MB; `None` when none is kept.
    pub kept_mb: Option<u64>,
}

/// Bring a server that has the capture dir up to this atlas: the pinned Node.js and browser first, the runner and what
/// it imports only once both run, and only then the removal of what an older runtime was made of. A download that fails
/// changes nothing. No root but the packages the download itself needs; the browser's libraries are already there on a
/// server that had a browser. A server without the capture dir is left alone: `None`.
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
    let mut done = Refreshed::default();
    if r.exec(&node_present_script()).await?.code != 0 {
        match install_node(r, target).await {
            Ok(()) => done.node_installed = true,
            Err(e) => done.failed = Some(e),
        }
    }
    if done.failed.is_none() {
        done.failed = install_browser(r, target).await.err();
    }
    if done.failed.is_none() {
        finish(r, target).await?;
    }
    let size = r.exec(&kept_size_script()).await?;
    done.kept_mb = size
        .stdout
        .trim()
        .parse::<u64>()
        .ok()
        .map(|kb| kb.div_ceil(1024));
    Ok(Some(done))
}

/// The runner's files, then the removal of an older runtime: the last step of `install` and of [`refresh`].
async fn finish(r: &Priv<'_>, target: &str) -> Result<()> {
    for (file, text) in capture_files() {
        let o = r
            .exec_stdin(&write_file_script(file), Some(text.as_bytes()))
            .await?;
        if o.code != 0 {
            return Err(fail(Failed::WriteFile(file), target, &o));
        }
    }
    let o = r.exec(&remove_old_runtime_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::CaptureDir, target, &o));
    }
    Ok(())
}

/// What `status` runs: one line per missing piece on stdout, nothing when all is there; exit 1
/// when anything is. The last check starts the browser once on an empty page.
pub fn status_script() -> String {
    format!(
        "{prelude}miss=0; m() {{ echo \"$1\"; miss=1; }}; \
         nv=$(as \"$n/node\" --version 2>/dev/null | head -n 1); \
         if [ -z \"$nv\" ]; then m \"runtime: Node.js v{node} is not installed in the capture runtime, run atlas crew browsers install\"; \
         elif [ \"$nv\" != v{node} ]; then m \"runtime: the capture runtime has Node.js $nv, atlas wants v{node}, run atlas crew browsers install\"; fi; \
         for f in runner.mjs browser.mjs; do [ -f \"$d/$f\" ] || m \"runner: $f is missing, run atlas crew browsers install\"; done; \
         [ -f \"$d/detectors.mjs\" ] || m 'detectors: missing (the runner imports it), run atlas crew browsers install'; \
         b=\"$d/browser/chrome-headless-shell\"; v=$(cat \"$d/browser/version\" 2>/dev/null); \
         if [ ! -x \"$b\" ]; then m 'browser: not installed, run atlas crew browsers install'; \
         else [ \"$v\" = {pin} ] || m \"browser: $v installed, atlas wants {pin}: run atlas crew browsers install\"; \
           lib=$(ldd \"$b\" 2>/dev/null | grep 'not found' | tr -d '\\t' | cut -d' ' -f1 | tr '\\n' ' '); \
           [ -z \"$lib\" ] || m \"libraries: missing $lib, run atlas crew browsers install\"; fi; \
         if [ $miss = 0 ]; then \
           err=$(cd \"$d\" && as \"$b\" --headless --no-sandbox --dump-dom about:blank 2>&1) \
             || m \"browser: does not start ($(echo \"$err\" | tail -n 1)), run atlas crew browsers install\"; \
         fi; \
         exit $miss",
        prelude = prelude(),
        node = NODE_VERSION,
        pin = BROWSER.version,
    )
}

/// What failed on the server, one message each (a verb phrase glued to a step name cannot be translated).
enum Failed<'a> {
    CaptureDir,
    WriteFile(&'a str),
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
    let (out, err) = said(o);
    let version = NODE_VERSION;
    let text = match o.code {
        NO_BUILD => t!(
            "cmd_crew_browsers_fail_node_arch",
            target = target,
            platform = out
        ),
        NO_DOWNLOADER => t!("cmd_crew_browsers_fail_node_no_downloader", target = target),
        DISK => disk_failure(out, target, NODE_NEED_MB),
        DOWNLOAD => t!(
            "cmd_crew_browsers_fail_node_download",
            target = target,
            host = NODE_HOST,
            version = version,
            reason = err
        ),
        CHECKSUM => {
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
        WONT_RUN => t!(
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

/// [`node_failure`] for [`browser_install_script`].
fn browser_failure(o: &Output, target: &str) -> anyhow::Error {
    let (out, err) = said(o);
    let version = BROWSER.version.as_str();
    let text = match o.code {
        NO_BUILD => t!(
            "cmd_crew_browsers_fail_browser_arch",
            target = target,
            platform = out
        ),
        NO_DOWNLOADER | NO_UNZIP => {
            t!("cmd_crew_browsers_fail_browser_tools", target = target)
        }
        DISK => disk_failure(out, target, BROWSER_NEED_MB),
        DOWNLOAD => t!(
            "cmd_crew_browsers_fail_browser_download",
            target = target,
            host = BROWSER_HOST,
            version = version,
            reason = err
        ),
        CHECKSUM => {
            let (want, got) = out.split_once(' ').unwrap_or((out, ""));
            t!(
                "cmd_crew_browsers_fail_browser_checksum",
                target = target,
                version = version,
                host = BROWSER_HOST,
                want = want,
                got = got
            )
        }
        WONT_RUN => t!(
            "cmd_crew_browsers_fail_browser_wont_run",
            target = target,
            version = version,
            reason = out
        ),
        _ => t!(
            "cmd_crew_browsers_fail_browser_file",
            target = target,
            reason = err
        ),
    };
    anyhow::anyhow!("{text}")
}

/// `(stdout, what went wrong)` of a script: stderr when it said something, else stdout.
fn said(o: &Output) -> (&str, &str) {
    let out = o.stdout.trim();
    let err = o.stderr.trim();
    (out, if err.is_empty() { out } else { err })
}

/// `out` is what [`disk_check`] printed: `<free MB> <dir>`.
fn disk_failure(out: &str, target: &str, need: u32) -> String {
    let (free, dir) = out.split_once(' ').unwrap_or((out, ""));
    t!(
        "cmd_crew_browsers_fail_disk",
        target = target,
        free = free,
        dir = dir,
        need = need
    )
}

/// The one thing root installs by name when a download cannot run: `packages`.
async fn apt_install(r: &Priv<'_>, target: &str, packages: &[&str]) -> Result<()> {
    let o = r.exec(&apt::root_script(packages)).await?;
    if o.code != 0 {
        return Err(fail(Failed::AptInstall, target, &o));
    }
    Ok(())
}

/// Put the pinned Node.js into the capture runtime of `target` (see [`node_install_script`]). A server with neither `curl` nor
/// `wget` gets the two packages that make `curl https://` work first.
pub async fn install_node(r: &Priv<'_>, target: &str) -> Result<()> {
    let mut o = r.exec(&node_install_script()).await?;
    if o.code == NO_DOWNLOADER {
        apt_install(r, target, &["ca-certificates", "curl"]).await?;
        o = r.exec(&node_install_script()).await?;
    }
    if o.code != 0 {
        return Err(node_failure(&o, target));
    }
    Ok(())
}

/// Put the pinned browser into the capture runtime of `target` (see [`browser_install_script`]), installing `unzip` or
/// `curl` first where a server has neither.
async fn install_browser(r: &Priv<'_>, target: &str) -> Result<()> {
    let mut o = r.exec(&browser_install_script()).await?;
    if matches!(o.code, NO_DOWNLOADER | NO_UNZIP) {
        apt_install(r, target, &["ca-certificates", "curl", "unzip"]).await?;
        o = r.exec(&browser_install_script()).await?;
    }
    if o.code != 0 {
        return Err(browser_failure(&o, target));
    }
    Ok(())
}

/// Install the capture runtime on the host. Idempotent: run it again to repair or to move to a new
/// pinned version. Shared with `atlas crew install --browsers`.
pub async fn install(r: &Priv<'_>, target: &str) -> Result<()> {
    let step = |m: &str| {
        eprintln!(
            "  {} {m}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Live)
        )
    };

    step(&t!("cmd_crew_browsers_step_dir"));
    let o = r.exec(&capture_root_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::CaptureDir, target, &o));
    }
    // The libraries first: the browser is only moved in once it runs.
    step(&t!("cmd_crew_browsers_step_apt_update"));
    let o = r.exec(&apt::update_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::AptUpdate, target, &o));
    }
    let release = r.exec(apt::RELEASE_SCRIPT).await?;
    let release = release.stdout.trim();
    match apt::packages(release) {
        Some(names) => {
            step(&t!("cmd_crew_browsers_step_apt", count = names.len()));
            apt_install(r, target, &names).await?;
        }
        None => step(&t!(
            "cmd_crew_browsers_step_libs_unknown",
            release = release
        )),
    }

    step(&t!("cmd_crew_browsers_step_node", version = NODE_VERSION));
    install_node(r, target).await?;

    step(&t!(
        "cmd_crew_browsers_step_download",
        version = BROWSER.version.as_str()
    ));
    install_browser(r, target).await?;
    finish(r, target).await?;

    println!(
        "  {} {}",
        atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
        t!("cmd_crew_browsers_ready", target = target)
    );
    Ok(())
}

/// What `status` prints on stdout for the host's answer (`code`, `stdout` of the status script): the ready line, or
/// one red `✗ ` line per missing piece. Not a success when the script said nothing and failed, or ssh failed (255).
/// Atlas Desktop reads exactly this text (`apps/desktop/src/lib/crew/browsers.ts`).
fn status_report(
    out: atlas_look::Out,
    target: &str,
    code: Option<i32>,
    stdout: &str,
) -> Result<String> {
    let lines = stdout.trim();
    if code == Some(255) {
        bail!("{}", t!("cmd_crew_cannot_reach_bare", target = target));
    }
    if lines.is_empty() {
        if code == Some(0) {
            return Ok(format!(
                "  {} {}\n",
                out.mark(atlas_look::Mark::Done),
                t!(
                    "cmd_crew_browsers_capture_ready",
                    target = target,
                    version = BROWSER.version.as_str()
                )
            ));
        }
        bail!("{}", t!("cmd_crew_check_failed", target = target));
    }
    Ok(lines
        .lines()
        .map(|l| format!("  {} {l}\n", out.mark(atlas_look::Mark::Failed)))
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
    let out = atlas_look::Out::stdout();
    print!("{}", status_report(out, target, Some(o.code), &o.stdout)?);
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

    /// Every script `install` and `update` run, in order.
    fn all_scripts() -> Vec<(&'static str, String)> {
        let names = apt::packages("ubuntu 24.04").unwrap();
        vec![
            ("node_present", node_present_script()),
            ("node_install", node_install_script()),
            ("browser_install", browser_install_script()),
            ("write", write_file_script("runner.mjs")),
            ("remove_old", remove_old_runtime_script()),
            ("root", apt::root_script(&names)),
            ("apt_update", apt::update_script()),
            ("status", status_script()),
        ]
    }

    // Nothing downloaded may run as root. The only scripts that use sudo for anything but "become the crew user" are the
    // apt-get ones atlas builds from its own lists; every other `sudo` is `sudo -u "$u"`.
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
                continue;
            }
            // Strip the helper that is `sudo -u "$u" env … "$@"`, then no bare sudo may be left.
            assert_eq!(
                count(&s, "sudo "),
                count(&s, "sudo -u \"$u\" "),
                "{name} has a sudo that is not 'sudo -u \"$u\"': {s}"
            );
        }
    }

    // The pin names a version and one sha256 per platform: a digest that is not 64 hex digits would refuse every
    // download, or (empty) end up as an unquoted hole in the shell.
    #[test]
    fn the_browser_pin_has_a_version_and_a_sha256_for_every_platform() {
        assert!(
            BROWSER.version.split('.').all(|n| n.parse::<u32>().is_ok()),
            "{}",
            BROWSER.version
        );
        for platform in ["linux64", "linux-arm64", "mac-arm64"] {
            let sha = &BROWSER.sha256[platform];
            assert!(
                sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                "{platform}: {sha}"
            );
        }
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

    // Safe to run twice: files are rewritten by `cat >`, the downloads are skipped when what is there is the pin,
    // `apt-get install` of installed packages is a no-op. Nothing appends, and nothing is deleted but the downloads' own
    // scratch, the tree they replace and the four names of an older runtime.
    #[test]
    fn install_is_idempotent_and_deletes_only_what_it_replaces() {
        let all: String = all_scripts()
            .into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!all.contains(">>"), "appends are not idempotent");
        let allowed = [
            "rm -rf \"$t\"",
            "rm -rf \"$1\"/.node-* \"$1\"/node.old",
            "rm -rf \"$1\"/.browser-* \"$1\"/browser.old",
            "rm -rf \"$d/node_modules\" \"$d/package.json\" \"$d/package-lock.json\" \"$d/browsers\"",
        ];
        for (at, _) in all.match_indices("rm ") {
            let rest = &all[at..];
            assert!(
                allowed.iter().any(|a| rest.starts_with(a)),
                "install deletes something else: {}",
                &rest[..rest.len().min(80)]
            );
        }
        assert!(!all.contains("--force"));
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
        const TOOLS: [&'static str; 20] = [
            "sh", "env", "cat", "tr", "cut", "tail", "head", "rm", "mkdir", "mv", "chmod", "tar",
            "ls", "grep", "sed", "gzip", "dirname", "shasum", "cp", "unzip",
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
        assert_eq!(code, Some(CHECKSUM));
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
        assert_eq!(code, Some(CHECKSUM));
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
        assert_eq!((code, out.as_str()), (Some(NO_BUILD), "Linux riscv64"));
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
        assert_eq!(code, Some(DOWNLOAD));
        assert!(err.contains("Could not resolve host: nodejs.org"), "{err}");
        assert!(h.scratch_left().is_empty());

        // Neither curl nor wget.
        let h = NodeHost::new();
        std::fs::remove_file(h.tmp.path().join("stubs/curl")).unwrap();
        let (code, _, _) = h.install();
        assert_eq!(code, Some(NO_DOWNLOADER));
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
        assert_eq!(code, Some(WONT_RUN));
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
            (out(NO_BUILD, "Linux riscv64", ""), "riscv64"),
            (out(NO_DOWNLOADER, "", ""), "curl"),
            (
                out(DISK, "100 /usr/local/lib/atlas-crew/capture", ""),
                "100",
            ),
            (
                out(DOWNLOAD, "", "curl: (6) Could not resolve host"),
                "Could not resolve host",
            ),
            (out(CHECKSUM, "aaaa bbbb", ""), "bbbb"),
            (out(WONT_RUN, "GLIBC_2.28 not found", ""), "GLIBC_2.28"),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for (failure, host) in [
            (
                node_failure as fn(&Output, &str) -> anyhow::Error,
                NODE_HOST,
            ),
            (browser_failure, BROWSER_HOST),
        ] {
            for (o, detail) in &cases {
                let msg = failure(o, "me@srv").to_string();
                assert!(msg.contains("me@srv"), "{msg}");
                assert!(msg.contains(detail), "{msg}");
                assert!(seen.insert(msg.clone()), "two failures say the same: {msg}");
                if o.code == DOWNLOAD || o.code == CHECKSUM {
                    assert!(msg.contains(host), "{msg}");
                }
                if o.code != NO_BUILD {
                    assert!(msg.contains(next), "no next command in: {msg}");
                }
            }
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
        for line in [
            format!("runtime: Node.js v{NODE_VERSION} is not installed in the capture runtime"),
            "runner: runner.mjs is missing".into(),
            "runner: browser.mjs is missing".into(),
            "detectors: missing".into(),
            "browser: not installed".into(),
        ] {
            assert!(text.contains(&line), "{line}: {text}");
        }
        assert!(
            !text.contains("does not start"),
            "no launch probe while pieces are missing: {text}"
        );
        // Contract with Atlas Desktop (`parseBrowsersStatus`, `crew_browsers_status`): what the command prints for
        // this real output is committed as a fixture both read. `UPDATE_FIXTURES=1` regenerates it.
        let printed = status_report(
            atlas_look::Out::plain(),
            "ubuntu@srv",
            out.status.code(),
            &text,
        )
        .unwrap();
        check_fixture("browsers-status-missing.txt", &printed);
        check_fixture(
            "browsers-status-ready.txt",
            &status_report(atlas_look::Out::plain(), "ubuntu@srv", Some(0), "").unwrap(),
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
        let out = atlas_look::Out::plain();
        assert_eq!(
            status_report(out, "h", Some(1), "runtime: missing (x)\nrunner: missing\n").unwrap(),
            "  ✗ runtime: missing (x)\n  ✗ runner: missing\n"
        );
        assert!(
            status_report(out, "h", Some(0), "")
                .unwrap()
                .contains(&atlas_i18n::t_in!(
                    "en",
                    "cmd_crew_browsers_capture_ready",
                    target = "h",
                    version = BROWSER.version.as_str()
                ))
        );
        assert!(status_report(out, "h", Some(1), "").is_err());
        assert!(status_report(out, "h", Some(255), "").is_err());
    }

    /// A server with a browser to download: `zip` is what Chrome for Testing serves, a folder with a
    /// `chrome-headless-shell` that is a shell script of `body`.
    #[cfg(unix)]
    impl NodeHost {
        fn serve_browser(&mut self, platform: &str, body: &str) {
            use std::os::unix::fs::PermissionsExt;
            let src = self.tmp.path().join(format!("zip-{platform}"));
            let dir = src.join(format!("chrome-headless-shell-{platform}"));
            std::fs::create_dir_all(&dir).unwrap();
            let shell = dir.join("chrome-headless-shell");
            std::fs::write(&shell, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).unwrap();
            let zip = self.tmp.path().join(format!("{platform}.zip"));
            let st = std::process::Command::new("zip")
                .args(["-qr"])
                .arg(&zip)
                .arg(".")
                .current_dir(&src)
                .status()
                .unwrap();
            assert!(st.success());
            self.set("TARBALL", &zip.to_string_lossy());
        }

        fn install_browser(&self) -> (Option<i32>, String) {
            std::fs::create_dir_all(self.cap()).unwrap();
            let o = self.run(&browser_install_script());
            (
                o.status.code(),
                String::from_utf8_lossy(&o.stdout).trim().to_string(),
            )
        }

        fn browser_version(&self) -> Option<String> {
            std::fs::read_to_string(self.cap().join("browser/version"))
                .ok()
                .map(|v| v.trim().to_string())
        }
    }

    // The browser is the pinned zip for the CPU, checked against the pin, moved in only once it runs; a second run
    // downloads nothing, and a download that is not the pinned one or does not start leaves what was there.
    #[cfg(unix)]
    #[test]
    fn the_pinned_browser_is_installed_once_and_only_when_it_is_the_pin_and_runs() {
        use std::os::unix::fs::PermissionsExt;
        for (arch, platform) in [("x86_64", "linux64"), ("aarch64", "linux-arm64")] {
            let mut h = NodeHost::new();
            h.set("FAKE_ARCH", arch);
            h.serve_browser(platform, "echo 'Google Chrome for Testing'");

            // Not the pinned file (no FAKE_SHA: the digest of the test zip): refused, nothing moved in.
            let (code, out) = h.install_browser();
            assert_eq!(code, Some(CHECKSUM), "{out}");
            assert!(out.starts_with(&BROWSER.sha256[platform]), "{out}");
            assert_eq!(h.browser_version(), None);

            h.set("FAKE_SHA", &BROWSER.sha256[platform]);
            let (code, out) = h.install_browser();
            assert_eq!(code, Some(0), "{out}");
            assert_eq!(h.browser_version(), Some(BROWSER.version.clone()));
            let url = format!(
                "https://{BROWSER_HOST}/chrome-for-testing-public/{}/{platform}/chrome-headless-shell-{platform}.zip",
                BROWSER.version
            );
            let log = std::fs::read_to_string(h.tmp.path().join("log")).unwrap();
            assert!(log.contains(&url), "{log}");
            let mode = std::fs::metadata(h.cap().join("browser/chrome-headless-shell"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o005, 0o005, "a crewmate is not the crew user");
            let downloads = h.downloads();
            assert_eq!(h.install_browser().0, Some(0));
            assert_eq!(h.downloads(), downloads, "a second run downloaded again");

            // A newer pin whose browser misses a library: the one that was there stays.
            std::fs::write(h.cap().join("browser/version"), "1.0").unwrap();
            h.serve_browser(
                platform,
                "echo 'error while loading shared libraries: libnss3.so' >&2; exit 127",
            );
            let (code, out) = h.install_browser();
            assert_eq!(code, Some(WONT_RUN));
            assert!(out.contains("libnss3.so"), "{out}");
            assert_eq!(h.browser_version().as_deref(), Some("1.0"));
            let left: Vec<_> = std::fs::read_dir(h.cap())
                .unwrap()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            assert_eq!(left, ["browser"], "scratch left behind");
        }
    }
}
