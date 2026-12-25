//! The `capture` tool of a crewmate: open a URL in real browsers at several widths and themes and
//! hand the agent the screenshots, so a UI change is looked at instead of guessed at.
//!
//! | file         | what it owns                                                                |
//! |--------------|-----------------------------------------------------------------------------|
//! | `spec.rs`    | the request, its validation, the runner's report, "every combination is in it" |
//! | `runner.mjs` | the capture script (embedded; `atlas crew browsers install` writes it next to the browser) |
//! | `browser.mjs` | the pinned browser over the DevTools protocol, which the runner imports |
//! | `browser.json` | the pinned browser: its version and the sha256 of each platform's download |
//! | `detectors.mjs` | TEMPORARY UI detectors the runner imports (ui#1290 stand-in), with `fixtures/`; `detectors.rs` reads their findings |
//! | `runas.rs`   | the runner as the crewmate, through the spawn helper (a server with isolation) |
//! | `limit.rs`   | how many captures one crewmate runs at once                                    |
//! | `guard.rs`   | the proxy the browser loads every page through                                 |
//! | this file    | running the runner (timeout, killed on cancel), the files, [`attach_captures`] |
//!
//! Where it runs: on a server where crewmates are their own Linux users, as the crewmate (`runas`), from the runtime in
//! `layout::CAPTURE_DIR`; anywhere else (a developer's machine) as the crew user, under `<hostd dir>/capture/`.
//! Either way the directory holds `runner.mjs`, the two modules it imports and `browser/` (the unpacked
//! `chrome-headless-shell`). Nothing here installs anything: that is `atlas crew browsers install`, which downloads as
//! the crew user and uses root only for an `apt-get install` of a fixed list of packages.

pub mod detectors;
#[cfg(unix)]
pub mod guard;
#[cfg(unix)]
pub mod limit;
#[cfg(unix)]
pub mod runas;
pub mod spec;

use atlas_core::sys::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::json;
use tokio::io::AsyncWriteExt;

use super::store::CrewStore;
#[cfg(unix)]
pub use runas::AsCrewmate;
pub use spec::{Combo, Reach, Spec};

/// The pinned browser (`browser.json`): a `chrome-headless-shell` of Chrome for Testing. It loads arbitrary pages, so
/// the version moves with Chrome's security releases; the digests are of downloads checked by hand, never read from
/// the server that serves the file.
#[derive(Debug, serde::Deserialize)]
pub struct BrowserPin {
    pub version: String,
    /// By Chrome for Testing platform: `linux64`, `linux-arm64`, `mac-arm64`.
    pub sha256: std::collections::BTreeMap<String, String>,
}

pub static BROWSER: std::sync::LazyLock<BrowserPin> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("browser.json")).expect("browser.json is checked by a test")
});

/// The one Node.js the capture runtime runs on (an LTS release, official binaries from nodejs.org), pinned like the browser:
/// `atlas crew browsers install` downloads exactly this version into `<capture dir>/node/` and checks the tarball against
/// the digests below, which are written here and not fetched, so a changed or hijacked download is refused. hostd starts
/// the runner as `<capture dir>/node/bin/node` and nothing else (`layout::capture_node`): the server's own `node` is never
/// used. The binaries need glibc >= 2.28 (Debian 10, Ubuntu 20.04 and newer).
pub const NODE_VERSION: &str = "24.24.0";

/// `sha256` of `node-v{NODE_VERSION}-linux-x64.tar.gz`, from `https://nodejs.org/dist/v{NODE_VERSION}/SHASUMS256.txt` and
/// checked against the downloaded file.
pub const NODE_SHA256_X64: &str =
    "dde10a3a9dc4b3a942ecd0aef322dd9ed3ad869eebe7988cfba8101efd6ea937";

/// `sha256` of `node-v{NODE_VERSION}-linux-arm64.tar.gz`.
pub const NODE_SHA256_ARM64: &str =
    "b6f6681e3560e4d61ffbcd6686e25640624276f4b6b28015647bbeee0fb9a5a8";

/// The runner script, written next to the browser at install.
pub const RUNNER_MJS: &str = include_str!("runner.mjs");

/// What drives the browser, imported by the runner (`./browser.mjs`).
pub const BROWSER_MJS: &str = include_str!("browser.mjs");

/// The UI detectors the runner imports (`./detectors.mjs`), written next to it at install.
/// TEMPORARY: it goes when `@codeatlasdev/ui/testing/detectors` (ui#1290) ships.
pub const DETECTORS_MJS: &str = include_str!("detectors.mjs");

/// A runtime installed before `browser/` keeps its browsers in `browsers/`, and its runner finds them only through this
/// variable (the spawn helper allows it with exactly this value). Until `atlas crew update` or `browsers install`
/// replaces such a runtime, its captures keep working.
pub(crate) fn old_runtime_env(runtime: &Path) -> Option<(&'static str, PathBuf)> {
    let browsers = runtime.join("browsers");
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    browsers
        .is_dir()
        .then_some(("PLAYWRIGHT_BROWSERS_PATH", browsers))
}

/// How long one capture may run before the runner is killed (a slow page across 16 cells).
const TIMEOUT: Duration = Duration::from_secs(300);

/// Test seams, set under [`TEST_LOCK`]: a program to run in place of `node runner.mjs` (it reads the
/// spec on stdin and prints the report, like the real runner) and a shorter timeout. They do not
/// exist in a release build.
#[cfg(test)]
pub(crate) static TEST_RUNNER: parking_lot::Mutex<Option<(PathBuf, Duration)>> =
    parking_lot::Mutex::new(None);
// Its users (`capture::tests`, `crew::tests::capture`) are Unix-only.
#[cfg(all(test, unix))]
pub(crate) static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The program that runs the capture, and how long it may take.
// tree-access: the capture runner (node, hostd's own script); no tree input
fn runner_command(dir: &Path) -> Result<(tokio::process::Command, Duration), String> {
    #[cfg(test)]
    if let Some((prog, timeout)) = TEST_RUNNER.lock().clone() {
        // tree-access: the capture runner (node, hostd's own script); no tree input
        return Ok((tokio::process::Command::new(prog), timeout));
    }
    let script = dir.join("runner.mjs");
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    if !script.is_file() {
        return Err(not_installed(&script));
    }
    // The runtime's own Node when it has one (a server), else the developer's `node`.
    let own = dir.join("node/bin/node");
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    let own_exists = own.is_file();
    // tree-access: the capture runner (node, hostd's own script); no tree input
    let mut c = tokio::process::Command::new(if own_exists {
        own
    } else {
        PathBuf::from("node")
    });
    c.no_window();
    c.arg(script);
    Ok((c, TIMEOUT))
}

/// The answer of a capture on a server whose runner is not there.
fn not_installed(script: &Path) -> String {
    format!(
        "capture: the browsers are not installed on this server ({} is missing). \
         Run `atlas crew browsers install <ssh-target>` from your computer; \
         `atlas crew browsers status <ssh-target>` says what else is missing",
        script.display()
    )
}

/// The end of a failed runner's output, for the error the agent reads.
fn tail(output: &str) -> String {
    let t: String = output
        .chars()
        .rev()
        .take(600)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    t.trim().to_string()
}

/// `<hostd dir>/capture`.
pub fn capture_dir(hostd_dir: &Path) -> PathBuf {
    hostd_dir.join("capture")
}

/// What a finished capture hands back.
#[derive(Debug)]
pub struct Captured {
    /// One PNG per requested combination, in matrix order, in `out_dir`.
    pub files: Vec<(Combo, PathBuf)>,
    /// The DOM report of each combination, when the spec asked for `dom`, in the same order.
    pub doms: Vec<(Combo, PathBuf)>,
    /// The detectors' findings of each combination, when the spec asked for `checks`, in the same
    /// order: a JSON list of [`detectors::Finding`].
    pub findings: Vec<(Combo, PathBuf)>,
    /// Whether each engine's own sandbox was on (`chromium`), when the runner says (`spec::Report::sandbox`).
    pub sandbox: std::collections::BTreeMap<String, bool>,
}

/// Run the runner for `spec`, writing PNGs under `out_dir`, and check the report covers every
/// combination. The child is killed when this future is dropped (a cancelled task) or when the
/// timeout passes.
pub async fn run(hostd_dir: &Path, spec: &Spec, out_dir: &Path) -> Result<Captured, String> {
    // A crewmate with a Linux user of its own: its runner runs as it (`runas`).
    #[cfg(unix)]
    if let Some(reach) = &spec.reach
        && let Some(runner) = &reach.runner
    {
        return runas::run(runner, reach, spec, out_dir).await;
    }
    let dir = capture_dir(hostd_dir);
    // For an isolated crewmate: the URL first (before any browser starts), then a proxy the browser is started with
    // that decides every connection the page makes, each hop of a redirect included (`guard`).
    #[cfg(unix)]
    let guard = match &spec.reach {
        Some(reach) => {
            reach.check_url(&spec.url).await?;
            Some(
                guard::Guard::start(reach)
                    .await
                    .map_err(|e| format!("capture: cannot start the network guard: {e}"))?,
            )
        }
        None => None,
    };
    let (mut cmd, timeout) = runner_command(&dir)?;
    if let Some((name, value)) = old_runtime_env(&dir) {
        cmd.env(name, value);
    }
    cmd.current_dir(dir_or_cwd(&dir))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("capture: cannot start the runner (is node installed?): {e}"))?;

    let mut input = json!(spec);
    input["out_dir"] = json!(out_dir);
    #[cfg(unix)]
    if let Some(g) = &guard {
        input["proxy"] = json!(g.url());
    }
    let mut stdin = child.stdin.take().expect("piped");
    // The runner reads all of stdin before it prints; a write error means it already died, which
    // the exit status below reports with its stderr.
    let _ = stdin.write_all(input.to_string().as_bytes()).await;
    drop(stdin);

    let out = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(r) => r.map_err(|e| format!("capture: the runner failed: {e}"))?,
        // `wait_with_output` consumed the child; dropping that future killed it (`kill_on_drop`).
        Err(_) => {
            return Err(format!(
                "capture: the runner took more than {} s and was stopped",
                timeout.as_secs()
            ));
        }
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "capture: the runner exited with {}: {}",
            out.status,
            tail(&err)
        ));
    }
    let report = spec::parse_report(&String::from_utf8_lossy(&out.stdout))?;
    collect(spec, report)
}

/// The files of a report that covers every combination of `spec`: the checks every capture passes, whoever ran it.
fn collect(spec: &Spec, report: spec::Report) -> Result<Captured, String> {
    let sandbox = report.sandbox.clone();
    let cells = spec::check_report(spec, &report)?;
    let mut files = vec![];
    let mut doms = vec![];
    let mut findings = vec![];
    for cell in cells {
        let combo = cell.combo;
        for (what, path) in [
            ("screenshot", Some(cell.png)),
            ("DOM report", cell.dom),
            ("findings", cell.findings),
        ] {
            let Some(path) = path else { continue };
            let p = PathBuf::from(&path);
            // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
            if !p.is_file() {
                return Err(format!(
                    "capture incomplete. {combo}: the runner reported {path} but the {what} file does not exist"
                ));
            }
            match what {
                "screenshot" => files.push((combo, p)),
                "DOM report" => doms.push((combo, p)),
                _ => findings.push((combo, p)),
            }
        }
    }
    Ok(Captured {
        files,
        doms,
        findings,
        sandbox,
    })
}

/// No isolation off Unix: there is no crewmate user to protect another one from.
#[cfg(not(unix))]
impl Reach {
    pub fn of(_: &CrewStore, _: &str) -> Result<Option<Self>, String> {
        Ok(None)
    }

    pub(crate) fn audited(self, _: Option<std::sync::Arc<crate::crew::audit::Audit>>) -> Self {
        self
    }
}

/// The runner runs in the capture dir (Node finds `node_modules` from the script, not the cwd, but a
/// fake runner and relative paths expect a real directory); fall back to the current one.
fn dir_or_cwd(dir: &Path) -> PathBuf {
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    if dir.is_dir() {
        dir.to_path_buf()
    } else {
        PathBuf::from(".")
    }
}

/// Attach `files` to the task as images of the agent ([`crate::crew::attachments::SOURCE_AGENT`]) and
/// return the names they are kept under. Storage, caps, names and the sniff of the bytes are
/// `crew::attachments`'s; the thread, the cards and the ui gate read them from the task.
pub fn attach_captures(
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    files: &[PathBuf],
) -> Result<Vec<String>, String> {
    crate::crew::attachments::store_agent(store, crewmate_id, task_id, files)
}

/// Removes a directory when dropped: the scratch dir of a run, whatever way the run ended.
pub(crate) struct RemoveOnDrop(pub(crate) PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Where the DOM reports of one task's captures are kept: `<crewmate dir>/dom/<task id>/`.
pub fn task_dom_dir(
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
) -> Result<PathBuf, String> {
    if !crate::crew::pane::is_plain_name(task_id) {
        return Err(format!("capture: {task_id:?} is not a task id"));
    }
    // tree-access: task_id is one plain name, checked just above (pane::is_plain_name)
    Ok(store.crewmate_dir(crewmate_id).join("dom").join(task_id))
}

/// A fresh scratch directory path for one run (`<capture dir>/runs/<id>`; the caller creates it).
pub(crate) fn scratch_dir(hostd_dir: &Path) -> PathBuf {
    capture_dir(hostd_dir)
        .join("runs")
        .join(crate::paths::new_id())
}

/// What the `capture` hook route does: validate, run, attach, and answer with the combinations
/// visited. `Err` is the message the agent sees as the tool's error.
#[cfg(all(test, unix))]
pub async fn handle(
    hostd_dir: &Path,
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    handle_with(hostd_dir, store, crewmate_id, task_id, args, None, None).await
}

/// [`handle`], recording what a capture learns about its browser in `audit`, and copying the screenshots into
/// `work_dir` (the agent's work tree) so each shot's `path` is a file the agent can open at once.
pub(crate) async fn handle_with(
    hostd_dir: &Path,
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    args: &serde_json::Value,
    audit: Option<std::sync::Arc<crate::crew::audit::Audit>>,
    work_dir: Option<&Path>,
) -> Result<serde_json::Value, String> {
    let dom_dir = task_dom_dir(store, crewmate_id, task_id)?;
    let mut spec = Spec::from_args(args)?;
    spec.reach = Reach::of(store, crewmate_id)?.map(|r| r.audited(audit));
    // The runner writes into a scratch dir that is removed whatever happens; what is kept is the copy
    // `attach_captures` stores with the task.
    let scratch = scratch_dir(hostd_dir);
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    std::fs::create_dir_all(&scratch)
        .map_err(|e| format!("capture: cannot make {}: {e}", scratch.display()))?;
    let _cleanup = RemoveOnDrop(scratch.clone());
    let captured = run(hostd_dir, &spec, &scratch).await?;
    let paths: Vec<PathBuf> = captured.files.iter().map(|(_, p)| p.clone()).collect();
    let names = attach_captures(store, crewmate_id, task_id, &paths)
        .map_err(|e| format!("capture: cannot keep the screenshots: {e}"))?;
    // The agent's own copies, there before the answer is: it opens them by path instead of looking for them.
    let staged = work_dir.map_or_else(Vec::new, |w| {
        crate::crew::attachments::stage_named(store, crewmate_id, task_id, &names, w)
    });
    // The DOM reports and the findings are JSON, not images: they are kept in the task's own `dom/`
    // folder (the scratch dir goes away with this call), never as attachments.
    let mut kept: std::collections::BTreeMap<PathBuf, String> = Default::default();
    if !captured.doms.is_empty() || !captured.findings.is_empty() {
        // Never makes `crew/<id>/` itself: a crewmate deleted while its capture ran has no folder to put them in.
        // tree-access: hostd's own crewmate directory (the crew store), never a crewmate's tree
        if !store.crewmate_dir(crewmate_id).is_dir() {
            return Err(format!("capture: crewmate {crewmate_id} is gone"));
        }
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        std::fs::create_dir_all(&dom_dir)
            .map_err(|e| format!("capture: cannot make {}: {e}", dom_dir.display()))?;
    }
    for (_, p) in captured.doms.iter().chain(&captured.findings) {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("capture: bad report name {}", p.display()))?
            .to_string();
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        std::fs::copy(p, dom_dir.join(&name))
            .map_err(|e| format!("capture: cannot keep the report {name}: {e}"))?;
        kept.insert(p.clone(), name);
    }
    let shots: Vec<_> = captured
        .files
        .iter()
        .zip(&names)
        .map(|((c, _), name)| {
            let mut shot = json!({
                "engine": c.engine.as_str(), "width": c.width, "theme": c.theme.as_str(),
                "name": name,
            });
            // Where the agent opens it: its copy in the work dir, relative to it. Only a file that is there.
            let rel = format!("{}/{task_id}/{name}", crate::crew::attachments::WORK_SUBDIR);
            if staged.contains(&rel) {
                shot["path"] = json!(rel);
            }
            if let Some((_, p)) = captured.doms.iter().find(|(dc, _)| dc == c) {
                shot["dom"] = json!(kept[p]);
                shot["dom_path"] = json!(dom_dir.join(&kept[p]));
            }
            if let Some((_, p)) = captured.findings.iter().find(|(dc, _)| dc == c) {
                shot["findings_file"] = json!(kept[p]);
                shot["findings_path"] = json!(dom_dir.join(&kept[p]));
                // What the agent acts on, without a second read: a report it cannot read is an error.
                shot["findings"] = match detectors::read(p) {
                    Ok(f) => json!(f),
                    Err(e) => json!({ "error": e }),
                };
            }
            shot
        })
        .collect();
    let mut out = json!({"url": spec.url, "visited": shots.len(), "shots": shots});
    let mut notes = vec![];
    if spec.retired_engine {
        notes.push(spec::RETIRED_NOTE);
    }
    if !staged.is_empty() {
        notes.push(
            "Every screenshot is saved in your working directory at its `path` (relative to it): open them with your file-reading tool, no search is needed. They are also attached to this task, where the person sees them.",
        );
    }
    if !notes.is_empty() {
        out["note"] = json!(notes.join(" "));
    }
    // Whether Chromium ran in its own sandbox (only a runner that ran as the crewmate says).
    if !captured.sandbox.is_empty() {
        out["sandbox"] = json!(captured.sandbox);
    }
    Ok(out)
}

#[cfg(all(test, unix))]
mod runas_tests;
#[cfg(all(test, unix))]
mod runner_tests;
#[cfg(all(test, unix))]
pub(crate) mod tests;
