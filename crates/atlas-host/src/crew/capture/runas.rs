//! The capture runner as the crewmate it captures for (#693).
//!
//! Before, `node runner.mjs` ran as the crew user: outside every crewmate's firewall chain and cgroup, with Chromium's
//! sandbox off, so a page that took over the browser could read every crewmate's `secrets.json` (gap N4 of the security
//! review). Now the spawn helper starts it as the crewmate's own Linux user (`<capture runtime>/node/bin/node <capture runtime>/runner.mjs`, the
//! one program besides an engine the helper starts, see `spawn::validate`), in that crewmate's memory cgroup and behind its
//! egress chain, which lets it reach nothing but the capture proxy (`guard`, on one of `GUARD_PORTS`, serving only this
//! crewmate's connections). What an exploited page reaches is then what the crewmate itself reaches.
//!
//! Where things are:
//!
//! * the runtime (`runner.mjs`, its modules, the browser) is `layout::CAPTURE_DIR`, owned by the crew user and readable
//!   by everyone: a crewmate cannot enter the crew home, and cannot change what it runs;
//! * the runner writes its files in `<work>/.atlas/capture/<run>/` of the crewmate: hostd cannot read the crewmate's
//!   home, and `work/` is the one place both reach (the crew group). The crewmate controls that tree, so hostd reads each
//!   file the runner names **beneath** it, never through a link (`layout::read_bytes_beneath`), copies it into its own
//!   scratch folder and works from the copy;
//! * the runner reads the spec on stdin and prints its report on stdout; through the helper stderr is merged into stdout,
//!   so the report is the last line of the output (`spec::parse_report`).
//!
//! Chromium's own sandbox is on when the kernel lets a user start one (user namespaces, no AppArmor restriction):
//! the runner launches with it, falls back to `--no-sandbox` only when the launch fails for want of one, and says which
//! in its report (`sandbox`), which hostd hands to the agent and the audit. (`sandbox: true` in the spec is what the
//! runner of an older runtime reads.)

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;

use super::spec::{self, Reach, Report, Spec};
use super::{Captured, RemoveOnDrop, TIMEOUT, collect, limit, not_installed};
use crate::crew::engine::launch::{Cmd, output_with_input};
use crate::crew::spawn::client::Client;
use crate::crew::spawn::layout::{self, Isolated, Setup};

/// Who the runner runs as, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsCrewmate {
    pub client: Client,
    /// `atlas-cm-<slug>`.
    pub user: String,
    /// The crewmate's checkout: where the runner's files appear, and the root hostd reads them beneath.
    pub work: PathBuf,
    /// Its `$HOME`: the runner's working directory (the crewmate can read it, the helper requires a directory of the
    /// crewmate's own).
    pub home: PathBuf,
    /// The capture runtime ([`layout::CAPTURE_DIR`]).
    pub runtime: PathBuf,
}

impl AsCrewmate {
    pub(super) fn of(setup: &Setup, iso: &Isolated) -> Self {
        Self {
            client: Client::at(&setup.socket),
            user: iso.user.clone(),
            work: iso.work(),
            home: iso.home(),
            runtime: setup.capture_dir.clone(),
        }
    }
}

/// The most the runner may print (the report is a few KB; the rest is browser noise).
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
/// The largest screenshot hostd copies out of a crewmate's tree, and the largest DOM or findings file.
const MAX_PNG: u64 = 64 * 1024 * 1024;
const MAX_JSON: u64 = 16 * 1024 * 1024;

/// [`super::run`] for a runner that runs as the crewmate.
pub(super) async fn run(
    r: &AsCrewmate,
    reach: &Reach,
    spec: &Spec,
    out_dir: &Path,
) -> Result<Captured, String> {
    // The URL first, before anything starts: the answer an agent reads for a page that is out of its reach.
    reach.check_url(&spec.url).await?;
    let script = r.runtime.join("runner.mjs");
    let node = PathBuf::from(layout::capture_node(&r.runtime.to_string_lossy()));
    // tree-access: the capture runtime, hostd's own and root-installed, never a crewmate's tree
    for needed in [&script, &node] {
        // tree-access: the capture runtime, hostd's own and root-installed, never a crewmate's tree
        if !needed.is_file() {
            return Err(not_installed(needed));
        }
    }
    // The crewmate's place among its running captures, held until the runner and its proxy are gone.
    let _place = limit::acquire(&r.runtime, &r.user).await;
    let guard = super::guard::Guard::start(reach)
        .await
        .map_err(|e| format!("capture: cannot start the network guard: {e}"))?;

    let run_id = crate::paths::new_id();
    let rel = format!("{}/{run_id}", layout::CAPTURE_RUNS);
    let theirs = r.work.join(&rel);
    // Whatever happens, what the runner left is removed (hostd is in the work folder's group, which may remove entries).
    let _cleanup = RemoveOnDrop(theirs.clone());

    let mut input = json!(spec);
    input["out_dir"] = json!(theirs);
    input["proxy"] = json!(guard.url());
    input["sandbox"] = json!(true);
    input["firewalled"] = json!(true);
    // Its loopback is its own: the browser reaches its dev server directly, and only the rest goes through the proxy.
    input["netns"] = json!(reach.net.is_some());
    input["sandbox_required"] = json!(reach.sandbox_required);
    let mut cmd = Cmd::new(&node.to_string_lossy(), &r.home.to_string_lossy());
    cmd.arg(&script);
    if let Some((name, value)) = super::old_runtime_env(&r.runtime) {
        cmd.env(name, value.to_string_lossy());
    }

    let timeout = timeout();
    let out = output_with_input(
        &r.client,
        &r.user,
        &cmd,
        input.to_string().as_bytes(),
        timeout,
        MAX_OUTPUT,
        "capture",
    )
    .await
    .map_err(|e| {
        if e.contains("timed out") {
            format!(
                "capture: the runner took more than {} s and was stopped",
                timeout.as_secs()
            )
        } else {
            format!("capture: the runner failed: {e}")
        }
    })?;
    if !out.success() {
        return Err(format!(
            "capture: the runner exited with {}: {}",
            out.code.map_or("a signal".to_string(), |c| c.to_string()),
            super::tail(&out.stdout)
        ));
    }
    let mut report = spec::parse_report(&out.stdout)?;
    // A browser that could not start in its own sandbox: said in the audit, and an error when the policy requires it.
    if report.sandbox.get("chromium") == Some(&false) {
        let reason = report
            .sandbox_reason
            .get("chromium")
            .cloned()
            .unwrap_or_else(|| "the launch with the sandbox failed".into());
        if let Some(audit) = &reach.audit {
            audit.record(
                Some(&reach.crewmate),
                "capture_sandbox",
                json!({
                    "chromium_sandbox": false,
                    "reason": reason,
                    "required": reach.sandbox_required,
                    // The capture was refused for it (the policy requires the sandbox), not run without.
                    "refused": reach.sandbox_required,
                }),
            );
        }
        if reach.sandbox_required {
            return Err(format!(
                "capture: Chromium could not start in its own sandbox ({reason}) and this server's policy requires it (capture_sandbox: required). On Ubuntu 24.04 allow it with `sysctl kernel.apparmor_restrict_unprivileged_userns=0` or an AppArmor profile for the capture browser (docs/crew.md, \"Where the capture runs\")"
            ));
        }
    }
    bring_home(r, &rel, &theirs, &mut report, out_dir).await?;
    collect(spec, report)
}

fn timeout() -> Duration {
    #[cfg(test)]
    if let Some((_, t)) = super::TEST_RUNNER.lock().clone() {
        return t;
    }
    TIMEOUT
}

/// Copy every file the report names out of the crewmate's tree into `out_dir` and point the report at the copies.
/// The report is the crewmate's own program's word: a path is accepted only when it is a plain file name directly in
/// the folder the runner was given, and it is read without following a link.
async fn bring_home(
    r: &AsCrewmate,
    rel: &str,
    theirs: &Path,
    report: &mut Report,
    out_dir: &Path,
) -> Result<(), String> {
    for shot in &mut report.shots {
        let png = (&mut shot.path, MAX_PNG);
        let dom = (&mut shot.dom, MAX_JSON);
        let findings = (&mut shot.findings, MAX_JSON);
        for (slot, max) in [png, dom, findings] {
            let Some(path) = slot.as_deref().filter(|p| !p.is_empty()) else {
                continue;
            };
            let name = Path::new(path)
                .strip_prefix(theirs)
                .ok()
                .and_then(|n| n.to_str())
                .filter(|n| crate::crew::pane::is_plain_name(n))
                .ok_or_else(|| {
                    format!("capture: the runner reported {path}, which is not a file of its own output folder")
                })?
                .to_string();
            let (work, from) = (r.work.clone(), format!("{rel}/{name}"));
            let bytes =
                tokio::task::spawn_blocking(move || layout::read_bytes_beneath(&work, &from, max))
                    .await
                    .map_err(|e| format!("capture: {e}"))?
                    .map_err(|e| {
                        format!("capture: cannot read {name} of the runner's output: {e}")
                    })?;
            let to = out_dir.join(&name);
            // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
            std::fs::write(&to, bytes).map_err(|e| format!("capture: cannot keep {name}: {e}"))?;
            *slot = Some(to.to_string_lossy().into_owned());
        }
    }
    Ok(())
}
