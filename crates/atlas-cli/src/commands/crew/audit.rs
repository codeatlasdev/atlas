//! `atlas crew audit verify|export|key`: the tamper evidence of a crew server's audit (R14, #711).
//!
//! The work on a server is `atlas hostd --audit-tool` (one JSON request on stdin, the answer on stdout) run as the crew
//! user over ssh, over the files hostd uses, so it works with hostd stopped. Verifying a file is offline and needs no
//! server: `atlas crew audit verify --file report.atlas-audit --key <public key>`.
//!
//! This machine **pins** what it has seen of a server (`~/.atlas/crew-audit-pins.json`: the server's key fingerprint and
//! the head of each log, `seq` and hash). The next verification checks that the server's log still holds that line
//! with that hash, which is what finds a cut tail or a log re-chained by someone who held the crew user. Exit codes:
//! `0` intact, `1` a chain broke or a pinned line changed, `3` no break but lines an older Atlas wrote are not
//! chained, `4` a signature does not verify or its key is not trusted, `2` usage.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use atlas_core::audit_chain::{self as ac, ExportReport, Pin, Status};
use atlas_core::sshsig;
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::layout::{INSTALL_DIR, WHICH_USER};
use super::{SshPort, transfer};
use crate::commands::AtlasCommand;
use crate::commands::deploy::remote::shq;

#[derive(Debug, Args)]
pub struct AuditArgs {
    #[command(subcommand)]
    pub command: AuditCommands,
}

#[derive(Debug, Subcommand)]
pub enum AuditCommands {
    /// Check the hash chain of a server's audit logs (or of an export file with --file) and the heads this machine pinned
    Verify(VerifyArgs),
    /// Write a signed, offline-verifiable export of a server's audit as one file
    Export(AuditExportArgs),
    /// Show the public key a server signs its audit with (the line `ssh-keygen -Y verify` needs), or rotate it
    Key(KeyArgs),
    /// Accept a server's changed audit history (or key) as the new baseline of this machine, and record it on the server
    Accept(AcceptArgs),
}

#[derive(Debug, Args)]
pub struct Selection {
    /// Only this crewmate's log (repeat for several)
    #[arg(long = "crewmate", value_name = "ID")]
    pub crewmates: Vec<String>,
    /// Include the crew-wide log (default: every log, unless a selection is given)
    #[arg(long)]
    pub crew: bool,
    /// Include the log of what paired phones commanded
    #[arg(long)]
    pub mobile: bool,
    /// Include the compressed archives of older lines (they are skipped by default)
    #[arg(long)]
    pub archives: bool,
}

impl Selection {
    /// `(crewmates, crew, mobile)` of the request: nothing selected is everything.
    fn scope(&self) -> (Option<Vec<String>>, bool, bool) {
        if self.crewmates.is_empty() && !self.crew && !self.mobile {
            return (None, true, true);
        }
        // `Some(empty)` is no crewmate at all (only `--crew` or `--mobile`).
        (Some(self.crewmates.clone()), self.crew, self.mobile)
    }
}

#[derive(Debug, Args)]
pub struct VerifyArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname); omit with --file
    pub ssh_target: Option<String>,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Verify this export file instead of a server: offline, any OS
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with = "ssh_target",
        required_unless_present = "ssh_target"
    )]
    pub file: Option<PathBuf>,
    /// With --file: the server's public key to trust (an `ssh-ed25519 AAAA…` line, a file holding it, or its `SHA256:…` fingerprint)
    #[arg(long, value_name = "KEY", requires = "file")]
    pub key: Option<String>,
    #[command(flatten)]
    pub select: Selection,
    /// Do not remember the heads this run saw (the pins are only ever checked)
    #[arg(long)]
    pub no_pin: bool,
    /// Print the report as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct AuditExportArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// File to write (default: atlas-audit-<host>-<date>.atlas-audit here). Never overwritten
    #[arg(short, long, value_name = "FILE")]
    pub output: Option<PathBuf>,
    #[command(flatten)]
    pub select: Selection,
    /// Only lines at or after this time (unix seconds)
    #[arg(long)]
    pub since: Option<u64>,
    /// Only lines at or before this time (unix seconds)
    #[arg(long)]
    pub until: Option<u64>,
    /// With --with-content: only this task's lines carry their content, the rest stay an envelope
    #[arg(long, value_name = "ID", requires = "with_content")]
    pub task: Option<String>,
    /// Carry the lines' content (after a second check against the secrets that exist now); the default is an envelope
    #[arg(long)]
    pub with_content: bool,
    /// Also sign with your own key (a private key file, or the public key of one in ssh-agent): ssh-keygen runs here
    #[arg(long, value_name = "KEY")]
    pub countersign: Option<PathBuf>,
    /// Print what was written as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct KeyArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print the one line `ssh-keygen -Y verify` needs (`allowed_signers`)
    #[arg(long)]
    pub allowed_signers: bool,
    /// Make a new key current: the old one keeps its public half and loses its secret half
    #[arg(long)]
    pub rotate: bool,
    /// Print the key as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct AcceptArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Only this log (`crew`, `mobile` or `crewmate:<id>`; repeat for several); default every one that changed
    #[arg(long = "log", value_name = "LOG")]
    pub logs: Vec<String>,
    /// Do not ask: accept what is listed
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Print what was accepted as JSON
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for AuditArgs {
    async fn run(self) -> Result<()> {
        match self.command {
            AuditCommands::Verify(a) => a.run().await,
            AuditCommands::Export(a) => a.run().await,
            AuditCommands::Key(a) => a.run().await,
            AuditCommands::Accept(a) => a.run().await,
        }
    }
}

// ── the pins of this machine ─────────────────────────────────────────────────

#[derive(Debug, Default, Serialize, Deserialize)]
struct PinFile {
    servers: BTreeMap<String, ServerPins>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ServerPins {
    key_id: String,
    pins: Vec<PinRec>,
    /// Logs whose pin was dropped because the crew log said the crewmate was deleted. One that comes back is a change:
    /// a deletion is not a way to get a new log pinned without a word.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gone: Vec<String>,
    /// `crewmate_deleted` lines of the crew log this machine has proven, so a deletion proven in one run still answers
    /// the `no_log` of a later one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deletions: Vec<String>,
    /// Logs proven only part of the way (`more`) and how long they have been.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    behind: Vec<BehindRec>,
    /// Deletion lines of the crew log for crewmates whose log was still there when it was proven: someone wrote that
    /// line. Evidence of tampering that outlives the sync that saw it: verify keeps saying it (exit 1) until the owner
    /// accepts it (`accept`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    contradicted: Vec<Contradiction>,
    /// More such lines were found than [`MAX_CONTRADICTED`] keeps (or one that cannot be listed): still an alert, until
    /// the owner accepts everything.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    contradicted_more: bool,
    /// The lines the owner accepted: a proof that reaches one again (the pinned crew line is the first line of the next
    /// proof) is not reported a second time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    accepted_lines: Vec<Contradiction>,
}

/// A `crewmate_deleted` line of the crew log (its `seq` and the hash of the line) for a crewmate whose log is still
/// there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Contradiction {
    id: String,
    seq: u64,
    hash: String,
}

/// The most contradictions kept, and the most accepted lines remembered.
const MAX_CONTRADICTED: usize = 100;
const MAX_ACCEPTED_LINES: usize = 200;

/// A crewmate id as hostd writes it: one plain path component.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A log that is in `more`: since when, for how many runs, and how far from its head it was the run before.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct BehindRec {
    log: String,
    since: u64,
    syncs: u32,
    gap: u64,
}

/// The most proven deletion lines kept.
const MAX_DELETIONS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PinRec {
    log: String,
    seq: u64,
    hash: String,
    /// When this machine saw it (unix seconds).
    seen: u64,
}

impl PinRec {
    fn pin(&self) -> Pin {
        Pin {
            log: self.log.clone(),
            seq: self.seq,
            hash: self.hash.clone(),
        }
    }
}

/// The most pins a server answers in one call (`atlas_host::crew::audit`'s bound): a machine asks in batches of this.
const BATCH: usize = 64;

fn pin_path() -> PathBuf {
    atlas_core::paths::atlas_home().join("crew-audit-pins.json")
}

fn load_pins(path: &Path) -> PinFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_pins(path: &Path, f: &PinFile) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    atlas_core::fs::write_atomic(
        path,
        serde_json::to_string_pretty(f)?.as_bytes(),
        atlas_core::fs::Mode::Exact(0o600),
    )
    .with_context(|| path.display().to_string())
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ── the server side ──────────────────────────────────────────────────────────

/// Shell that runs one `--audit-tool` request as the crew user in its data dir. The request is JSON, quoted whole.
fn tool_script(request: &Value) -> String {
    format!(
        "u=$({WHICH_USER}); printf %s {} | sudo -n -u \"$u\" {INSTALL_DIR}/atlas hostd --audit-tool --dir \"/var/lib/$u/.atlas\"",
        shq(&request.to_string())
    )
}

async fn ask(ssh: SshPort, target: &str, request: &Value, what: &str) -> Result<Value> {
    let out = ssh
        .remote(target)
        .exec(&tool_script(request))
        .await
        .with_context(|| target.to_string())?;
    if out.code != 0 {
        bail!(transfer::explain_failure(
            target,
            what,
            out.code,
            &out.stderr
        ));
    }
    serde_json::from_str(&out.stdout)
        .with_context(|| t!("cmd_crew_audit_answer_unreadable", target = target))
}

fn status_word(s: Status) -> String {
    match s {
        Status::Ok => t!("cmd_crew_audit_ok"),
        Status::Partial => t!("cmd_crew_audit_partial"),
        Status::Broken => t!("cmd_crew_audit_broken"),
        Status::Empty => t!("cmd_crew_audit_empty"),
    }
}

fn print_report(log: &str, name: Option<&str>, r: &ac::Report) {
    let who = name.map_or(log.to_string(), |n| format!("{log} ({n})"));
    println!(
        "{}",
        t!(
            "cmd_crew_audit_log_line",
            log = who,
            status = status_word(r.status),
            lines = r.lines,
            first = r.first_seq.unwrap_or(0),
            last = r.last_seq.unwrap_or(0)
        )
    );
    for s in r.segments.iter().filter(|s| s.kind == "unchained") {
        println!(
            "  {}",
            t!(
                "cmd_crew_audit_unchained",
                from = s.from_seq,
                to = s.to_seq,
                sealed = s.sealed_by.map_or("-".to_string(), |b| b.to_string())
            )
        );
    }
    for b in &r.breaks {
        println!(
            "  {}",
            t!(
                "cmd_crew_audit_break",
                seq = b.seq,
                next = b.successor.unwrap_or(b.seq),
                reason = b.reason.as_str()
            )
        );
    }
}

fn exit_for(code: i32) -> Result<()> {
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

/// The exit code once the pins are decided: a failed pin is `1`; a pin proven only part of the way (`more`) is `3` when
/// nothing worse was found, so a script never reads "verified" for a log whose tail was not reached.
fn pin_exit(code: i32, failed: bool, checked: &[Checked]) -> i32 {
    if failed {
        1
    } else if code == 0 && checked.iter().any(|c| c.status == "more") {
        3
    } else {
        code
    }
}

/// What a failed pin says to the person.
fn pin_sentence(status: &str, log: &str, seq: u64, since: u64) -> String {
    match status {
        "aged_out" | "too_long" => t!(
            "cmd_crew_audit_pin_unverified",
            log = log,
            seq = seq,
            since = since
        ),
        "shorter" => t!(
            "cmd_crew_audit_pin_shorter",
            log = log,
            seq = seq,
            since = since
        ),
        _ => t!(
            "cmd_crew_audit_pin_changed",
            log = log,
            seq = seq,
            since = since
        ),
    }
}

impl AcceptArgs {
    async fn run(self) -> Result<()> {
        let path = pin_path();
        let mut file = load_pins(&path);
        let known = file.servers.entry(self.ssh_target.clone()).or_default();
        let (ssh, target) = (self.ssh, self.ssh_target.clone());
        let ask_it = |req: Value| {
            let target = target.clone();
            async move { ask(ssh, &target, &req, "audit").await }
        };
        let n = accept_flow(&ask_it, known, &self.logs, self.yes).await?;
        match n {
            None => println!("{}", t!("cmd_crew_audit_accept_nothing")),
            Some(0) => {
                println!("{}", t!("cmd_crew_audit_accept_refused"));
                std::process::exit(1);
            }
            Some(n) => {
                save_pins(&path, &file)?;
                if self.json {
                    println!("{}", json!({"accepted": n}));
                } else {
                    println!("{}", t!("cmd_crew_audit_accept_done", n = n));
                }
            }
        }
        Ok(())
    }
}

/// What `accept` does with the pins in `known`: check them, list what failed (and a deleted crewmate's log that came
/// back, and a changed key), ask unless `yes`, record each on the server and replace the pin with the head the person
/// was shown. `None`: nothing failed; `Some(0)`: the person said no; `Some(n)`: n accepted.
async fn accept_flow<F, Fut>(
    ask: &F,
    known: &mut ServerPins,
    logs: &[String],
    yes: bool,
) -> Result<Option<usize>>
where
    F: Fn(Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let (checked, _) = check_pins(
        ask,
        &known.pins.clone(),
        None,
        &known.deletions.clone(),
        &known.accepted_lines.clone(),
        &known.contradicted.clone(),
    )
    .await?;
    let key = ask(json!({"op": "key"})).await?;
    let key_id = key["key_id"].as_str().unwrap_or("").to_string();
    let wanted = |log: &str| logs.is_empty() || logs.iter().any(|l| l == log);
    // A contradiction is accepted against the pin this machine just proved of that crewmate's log, never against a
    // head the server names now: nothing of the log's history is replaced. One with no such pin (the crewmate's log is
    // gone, or was never pinned) is accepted by the line alone, with no pin at all: the server records it only for a
    // log it does not have, and checks the exact deletion line either way, so it can never be stuck for good.
    let proven_pin = |log: &str| {
        checked
            .iter()
            .find(|c| c.rec.log == log && c.status == "ok")
            .map(|c| c.rec.clone())
    };
    let mut ready: Vec<(Contradiction, Option<PinRec>)> = vec![];
    for c in known
        .contradicted
        .iter()
        .filter(|c| wanted(&format!("crewmate:{}", c.id)))
    {
        ready.push((c.clone(), proven_pin(&format!("crewmate:{}", c.id))));
    }
    let more = known.contradicted_more && logs.is_empty();
    let mut failed: Vec<Checked> = checked
        .into_iter()
        .filter(|c| {
            matches!(c.status, "changed" | "shorter" | "aged_out" | "too_long")
                && wanted(&c.rec.log)
        })
        .collect();
    // A log that was deleted and is back is held against the head the server shows now, as if pinned at nothing.
    for log in known.gone.clone().into_iter().filter(|l| wanted(l)) {
        let reply =
            ask(json!({"op": "proof", "pins": [{"log": log, "seq": 0, "hash": "0".repeat(64)}]}))
                .await?;
        if let Some(head) = head_of(&reply, &log) {
            failed.push(Checked {
                rec: PinRec {
                    log,
                    seq: 0,
                    hash: "0".repeat(64),
                    seen: now(),
                },
                status: "changed",
                head: Some(head),
                progress: None,
                unproven: false,
                gap: 0,
            });
        }
    }
    let key_changed = !known.key_id.is_empty() && known.key_id != key_id && wanted("key");
    if failed.is_empty() && !key_changed && ready.is_empty() && !more {
        return Ok(None);
    }
    let short = |h: &str| h.chars().take(12).collect::<String>();
    for (c, pin) in &ready {
        println!("{}", t!("cmd_crew_audit_deleted_alive", id = c.id.as_str()));
        match pin {
            Some(pin) => println!(
                "  {}",
                t!(
                    "cmd_crew_audit_accept_contradicted",
                    seq = c.seq,
                    pinSeq = pin.seq,
                    pinHash = short(&pin.hash)
                )
            ),
            None => println!(
                "  {}",
                t!(
                    "cmd_crew_audit_accept_no_pin",
                    id = c.id.as_str(),
                    seq = c.seq
                )
            ),
        }
    }
    if more {
        println!("{}", t!("cmd_crew_audit_contradicted_more"));
    }
    for c in &failed {
        println!(
            "{}",
            pin_sentence(c.status, &c.rec.log, c.rec.seq, c.rec.seen)
        );
        println!(
            "  {}",
            t!(
                "cmd_crew_audit_accept_pinned",
                seq = c.rec.seq,
                hash = short(&c.rec.hash),
                head = c.head.as_ref().map_or(0, |h| h.seq),
                headHash = c.head.as_ref().map_or(String::new(), |h| short(&h.hash))
            )
        );
    }
    if key_changed {
        println!(
            "{}",
            t!(
                "cmd_crew_audit_key_changed",
                old = known.key_id.as_str(),
                new = key_id.as_str()
            )
        );
    }
    if !yes && !super::ask_yes_no(&t!("cmd_crew_audit_accept_prompt"), false)? {
        return Ok(Some(0));
    }
    // The server first: a server that cannot record the acceptance is not accepted, and the pins stay.
    for c in &failed {
        let Some(h) = &c.head else { continue };
        ask(
            json!({"op": "accept", "log": c.rec.log, "seq": c.rec.seq, "hash": c.rec.hash,
                   "new_seq": h.seq, "new_hash": h.hash}),
        )
        .await?;
    }
    if key_changed {
        ask(json!({"op": "accept", "key_id": key_id})).await?;
        known.key_id = key_id;
    }
    // Each contradiction on its own: the pin this machine proved is both the old and the new head, the line is named, and
    // one the server refuses stays an alert without stopping the others.
    let mut accepted = 0;
    for (c, pin) in ready {
        let (log, seq, hash) = pin.map_or_else(
            || (format!("crewmate:{}", c.id), 0, "0".repeat(64)),
            |p| (p.log, p.seq, p.hash),
        );
        let done = ask(json!({"op": "accept", "log": log, "seq": seq, "hash": hash,
                   "new_seq": seq, "new_hash": hash,
                   "reason": "contradicted", "line_seq": c.seq, "line_hash": c.hash}))
        .await;
        match done {
            Ok(_) => {
                known.contradicted.retain(|k| k != &c);
                known.accepted_lines.push(c);
                accepted += 1;
            }
            Err(e) => println!(
                "{}",
                t!(
                    "cmd_crew_audit_accept_failed",
                    id = c.id.as_str(),
                    error = format!("{e:#}")
                )
            ),
        }
    }
    let extra = known
        .accepted_lines
        .len()
        .saturating_sub(MAX_ACCEPTED_LINES);
    known.accepted_lines.drain(..extra);
    if more && known.contradicted.is_empty() {
        known.contradicted_more = false;
        accepted += 1;
    }
    for c in &failed {
        known.pins.retain(|p| p.log != c.rec.log);
        known.gone.retain(|g| g != &c.rec.log);
        // The accepted head becomes the pin (not whatever the head is by the next look): the next sync proves from it.
        if let Some(h) = &c.head {
            known.pins.push(PinRec {
                log: c.rec.log.clone(),
                seq: h.seq,
                hash: h.hash.clone(),
                seen: now(),
            });
        }
    }
    Ok(Some(failed.len() + usize::from(key_changed) + accepted))
}

impl VerifyArgs {
    async fn run(self) -> Result<()> {
        if let Some(file) = &self.file {
            return verify_file(file, self.key.as_deref(), self.json);
        }
        let target = self.ssh_target.clone().unwrap_or_default();
        let path = pin_path();
        let mut pins = load_pins(&path);
        let known = pins.servers.entry(target.clone()).or_default();
        let (crewmates, crew, mobile) = self.select.scope();
        let request = json!({
            "op": "verify", "crewmates": crewmates, "crew": crew, "mobile": mobile,
            "archives": self.select.archives,
            "pins": known.pins.iter().take(BATCH).map(PinRec::pin).collect::<Vec<_>>(),
        });
        let answer = ask(self.ssh, &target, &request, "audit verify").await?;
        let mut code = 0;
        let mut human = vec![];
        let mut reports = vec![];
        for l in answer["logs"].as_array().into_iter().flatten() {
            let r: ac::Report = serde_json::from_value(l["report"].clone()).context("a report") // i18n-ignore: internal contract
                ?;
            human.push((
                l["log"].as_str().unwrap_or("").to_string(),
                l["name"].as_str().map(str::to_string),
                r.clone(),
            ));
            code = code.max(match r.status {
                Status::Broken => 1,
                Status::Partial => 3,
                _ => 0,
            });
            reports.push(r);
        }
        // Rank the exit codes: a broken chain (1) outranks partial (3).
        if human.iter().any(|(_, _, r)| r.status == Status::Broken) {
            code = 1;
        }
        let (ssh, target_for_ask) = (self.ssh, target.clone());
        let ask_it = |req: Value| {
            let target = target_for_ask.clone();
            async move { ask(ssh, &target, &req, "audit").await }
        };
        let key_id = answer["key_id"].as_str().unwrap_or("").to_string();
        let key_changed = !known.key_id.is_empty() && known.key_id != key_id;
        let key_new = known.key_id.is_empty();
        // Decided here, from the lines the server returned: its own verdict is only what it thinks. What is proven is
        // remembered (never over a change: a pin that failed stays, so the next run says so again).
        let Judged {
            checked,
            alerts,
            notices,
            behind,
            contradicted,
            contradicted_more,
        } = judge_answer(&ask_it, known, &answer, !self.no_pin, !key_changed).await?;
        code = pin_exit(
            code,
            !alerts.is_empty() || !contradicted.is_empty() || contradicted_more,
            &checked,
        );
        if key_changed {
            code = code.max(4);
        }
        if self.json {
            println!(
                "{}",
                json!({"logs": answer["logs"],
                       "pins": checked.iter().map(|c| json!({"log": c.rec.log, "seq": c.rec.seq, "status": c.status})).collect::<Vec<_>>(),
                       "contradicted": contradicted.iter().map(|c| &c.id).collect::<Vec<_>>(),
                       "contradicted_more": contradicted_more,
                       "behind": behind.iter().map(|(l, g)| json!({"log": l, "gap": g})).collect::<Vec<_>>(),
                       "notices": notices.iter().map(|n| json!({"log": n.log, "unproven": n.unproven})).collect::<Vec<_>>(),
                       "key_id": key_id, "key_changed": key_changed,
                       "isolated": answer["isolated"], "exit": code})
            );
        } else {
            for (log, name, r) in &human {
                print_report(log, name.as_deref(), r);
            }
            for (log, seq, status, seen) in &alerts {
                println!(
                    "\x1b[31m!\x1b[0m {}",
                    pin_sentence(status, log, *seq, *seen)
                );
            }
            for n in &notices {
                println!("  {}", n.sentence());
            }
            for c in &contradicted {
                println!(
                    "\x1b[31m!\x1b[0m {}",
                    t!("cmd_crew_audit_deleted_alive", id = c.id.as_str())
                );
            }
            if contradicted_more {
                println!(
                    "\x1b[31m!\x1b[0m {}",
                    t!("cmd_crew_audit_contradicted_more")
                );
            }
            for (log, gap) in &behind {
                println!(
                    "\x1b[33m!\x1b[0m {}",
                    t!("cmd_crew_audit_behind", log = log.as_str(), gap = *gap)
                );
            }
            if key_changed {
                println!(
                    "\x1b[31m!\x1b[0m {}",
                    t!(
                        "cmd_crew_audit_key_changed",
                        old = known.key_id.as_str(),
                        new = key_id.as_str()
                    )
                );
            } else if key_new {
                println!("  {}", t!("cmd_crew_audit_key_new", key = key_id.as_str()));
            }
            if answer["isolated"] == json!(false) {
                println!("  {}", t!("cmd_crew_audit_exposed"));
            }
        }
        if !self.no_pin && !key_changed {
            known.key_id = key_id;
        }
        if !self.no_pin {
            save_pins(&path, &pins)?;
        }
        exit_for(code)
    }
}

/// How far a pin got.
#[derive(Debug, PartialEq, Eq)]
enum Decided {
    /// Decided.
    Status(ac::PinStatus),
    /// Checked up to this line (the budget of one sync ran out): it is the pin from now on, and the next sync goes on.
    Progress(Pin),
}

/// What this machine decides about one pin, from what the server returned for it and never from its own verdict (see
/// [`ac::judge_pin`]): the first page of the proof is in `reply`, the next ones are asked for through `more` (the
/// last line of a page is the pin of the next). A sync reads at most [`ac::PROOF_MAX_PAGES`] pages or
/// [`ac::PROOF_MAX_TOTAL_BYTES`] bytes of one log, and [`ac::PROOF_MAX_SYNC_BYTES`] of all of them (`spent`); what was proven by then is kept as the new pin
/// ([`Decided::Progress`]), so a long history is proven over a few syncs and is never `too_long` for being long. Gives
/// the lines of the crew log that were read too (what it says about a deleted crewmate).
async fn decide_pin<F, Fut>(
    pin: &Pin,
    reply: &Value,
    spent: &mut usize,
    mut more: F,
) -> Result<(Decided, Vec<String>)>
where
    F: FnMut(Pin) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let of = |r: &Value, p: &Pin| {
        r["pins"].as_array().and_then(|a| {
            a.iter()
                .find(|e| e["log"] == p.log.as_str() && e["seq"] == p.seq)
                .cloned()
        })
    };
    let page = |e: &Option<Value>| -> (Vec<String>, bool) {
        let lines = e.as_ref().map_or_else(Vec::new, |e| {
            e["proof"]["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_str().map(str::to_string))
                .collect()
        });
        (
            lines,
            e.as_ref().is_some_and(|e| e["proof"]["truncated"] == true),
        )
    };
    let entry = of(reply, pin);
    let server = entry
        .as_ref()
        .and_then(|e| serde_json::from_value::<ac::PinStatus>(e["status"].clone()).ok());
    let head = head_of(reply, &pin.log);
    let (mut lines, mut truncated) = page(&entry);
    let (mut at, mut seen, mut bytes) = (pin.clone(), vec![], 0usize);
    for page_no in 1.. {
        let got = lines.iter().map(String::len).sum::<usize>();
        bytes += got;
        *spent += got;
        if pin.log == "crew" {
            seen.extend(lines.iter().cloned());
        }
        match ac::judge_pin(&at, server, head.as_ref(), &lines, truncated) {
            ac::Proof::Done(s) => return Ok((Decided::Status(s), seen)),
            ac::Proof::More(next) => {
                if page_no >= ac::PROOF_MAX_PAGES
                    || bytes > ac::PROOF_MAX_TOTAL_BYTES
                    || *spent > ac::PROOF_MAX_SYNC_BYTES
                {
                    return Ok((Decided::Progress(next), seen));
                }
                let r = more(next.clone()).await?;
                (lines, truncated) = page(&of(&r, &next));
                at = next;
            }
        }
    }
    unreachable!("the loop returns")
}

/// A pin of this machine and what the server's answer makes of it.
struct Checked {
    rec: PinRec,
    /// `ok`, `changed`, `shorter`, `aged_out`, `too_long`, `no_log` (a crewmate the crew log says was deleted) or
    /// `more` (proven part of the way: see `progress`).
    status: &'static str,
    /// The head the server reported for the log.
    head: Option<ac::Head>,
    /// For `more`: the line this machine proved up to, the pin from now on (none: the pin stays, a decision waits).
    progress: Option<Pin>,
    /// For `no_log`: lines of the crewmate's log that this machine never checked went with the deletion.
    unproven: bool,
    /// For `more`: how many lines are left between the line proven up to and the head.
    gap: u64,
}

fn head_of(reply: &Value, log: &str) -> Option<ac::Head> {
    reply["heads"]
        .as_array()?
        .iter()
        .find(|h| h["log"] == log)
        .and_then(|h| {
            Some(ac::Head {
                seq: h["seq"].as_u64()?,
                hash: h["hash"].as_str()?.to_string(),
            })
        })
}

/// Decide every pin this machine holds for the server. `first` is the answer of the call that already carried the first
/// batch of pins (a `verify`); the others are asked in batches of the most the server answers (`op: proof`, which
/// carries the signed heads of those logs too). A `no_log` is an answer only for a crewmate whose deletion the crew
/// log says (inside the part of it that was proven, in this sync or an earlier one), naming the pinned line or a later
/// one; for anything else it is a change. While the crew log itself is only proven part of the way and has not said so
/// yet, such a `no_log` waits for a later sync.
async fn check_pins<F, Fut>(
    ask: &F,
    pins: &[PinRec],
    first: Option<&Value>,
    deletions: &[String],
    accepted: &[Contradiction],
    held: &[Contradiction],
) -> Result<(Vec<Checked>, Deletions)>
where
    F: Fn(Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let mut results: Vec<(PinRec, Decided, Option<ac::Head>, Vec<String>)> = vec![];
    let mut spent = 0usize;
    // Every log that has a head in any answer of this sync: the logs that are there.
    let mut alive: std::collections::HashSet<String> = Default::default();
    for (i, batch) in pins.chunks(BATCH).enumerate() {
        let wanted: Vec<Pin> = batch.iter().map(PinRec::pin).collect();
        let reply = match (i, first) {
            (0, Some(r)) => r.clone(),
            _ => ask(json!({"op": "proof", "pins": wanted})).await?,
        };
        for h in reply["heads"].as_array().into_iter().flatten() {
            if let Some(log) = h["log"].as_str() {
                alive.insert(log.to_string());
            }
        }
        for rec in batch {
            let (decided, lines) = decide_pin(&rec.pin(), &reply, &mut spent, |next| async move {
                ask(json!({"op": "proof", "pins": [next]})).await
            })
            .await?;
            let head = head_of(&reply, &rec.log);
            results.push((rec.clone(), decided, head, lines));
        }
    }
    // A deletion line for a crewmate whose log is still there is false (or its id was reused): it is not kept and not
    // used, and it is said.
    let is_alive = |id: &str| alive.contains(&format!("crewmate:{id}"));
    // The lines the owner accepted, and the ones already listed and waiting for them, are said once: the pinned crew
    // line is the first line of the next proof, and such a line must not answer a later `no_log` either (the crewmate's
    // log going is not a deletion because a line the owner called false says so).
    let skip: Vec<Contradiction> = accepted.iter().chain(held).cloned().collect();
    // The crew log, as far as it was proven (to its head, or to the line this sync got to): what it says about deleted
    // crewmates is kept, so a deletion proven in this sync still answers the `no_log` of a later one. The list holds
    // [`MAX_CONTRADICTED`] lines: a log with more is proven only up to the line before the first that does not fit, so
    // the next sync (after the owner accepted the listed ones) lists the rest instead of losing them.
    let crew_upto = |results: &[(PinRec, Decided, Option<ac::Head>, Vec<String>)]| {
        results
            .iter()
            .find(|(r, ..)| r.log == "crew")
            .and_then(|(_, d, h, _)| match d {
                Decided::Status(ac::PinStatus::Ok) => h.as_ref().map(|h| h.seq),
                Decided::Progress(p) => Some(p.seq),
                _ => None,
            })
    };
    let mut cut = false;
    if let (Some(i), Some(upto)) = (
        results.iter().position(|(r, ..)| r.log == "crew"),
        crew_upto(&results),
    ) {
        let room = MAX_CONTRADICTED.saturating_sub(held.len());
        if let Some(p) = contradiction_cut(
            &results[i].3,
            &results[i].0.pin(),
            upto,
            &is_alive,
            &skip,
            room,
        ) {
            results[i].1 = Decided::Progress(p);
            cut = true;
        }
    }
    let crew = results.iter().find(|(r, ..)| r.log == "crew");
    let crew_state = crew.map(|(_, d, h, _)| match d {
        Decided::Status(ac::PinStatus::Ok) => h.as_ref().map(|h| (h.seq, false)),
        Decided::Progress(p) => Some((p.seq, true)),
        _ => None,
    });
    let proven_now = match (crew, crew_state.flatten()) {
        (Some((_, _, _, lines)), Some((upto, _))) => ac::proven_deletions(lines, upto),
        _ => vec![],
    };
    // One that cannot be listed (not an id hostd writes, no `seq`) still counts: it is `unlisted`.
    let mut contradicted: Vec<Contradiction> = vec![];
    let mut unlisted = false;
    for l in &proven_now {
        let Some(id) = ac::deletion_id(l).filter(|id| is_alive(id)) else {
            continue;
        };
        let seq = serde_json::from_str::<Value>(l)
            .ok()
            .and_then(|v| v["seq"].as_u64());
        let c = Contradiction {
            seq: seq.unwrap_or(0),
            hash: ac::hash_line(l),
            id,
        };
        if skip.contains(&c) {
            continue;
        }
        if seq.is_none() || !valid_id(&c.id) {
            unlisted = true;
        } else {
            contradicted.push(c);
        }
    }
    contradicted.sort();
    contradicted.dedup();
    let known_lines: Vec<String> = deletions
        .iter()
        .chain(proven_now.iter())
        .filter(|l| ac::deletion_id(l).is_some_and(|id| !is_alive(&id)))
        .filter(|l| !contradiction_of(l).is_some_and(|c| skip.contains(&c)))
        .cloned()
        .collect();
    let checked: Vec<Checked> = results
        .into_iter()
        .map(|(rec, decided, head, _)| {
            let (status, mut progress, mut unproven, mut gap);
            progress = None;
            unproven = false;
            gap = 0;
            match decided {
                Decided::Progress(p) => {
                    status = "more";
                    gap = head.as_ref().map_or(0, |h| h.seq.saturating_sub(p.seq));
                    progress = Some(p);
                }
                Decided::Status(ac::PinStatus::NoLog) => {
                    // Lines of the crew log proven so far (this sync's and earlier ones): a deletion in them is an
                    // answer, whether or not the crew log has reached its head.
                    let named = rec
                        .log
                        .strip_prefix("crewmate:")
                        .filter(|_| crew_state.flatten().is_some())
                        .and_then(|id| ac::deletion_head(&known_lines, id, &rec.pin(), u64::MAX));
                    match (named, crew_state.flatten()) {
                        (Some(q), _) => {
                            status = "no_log";
                            unproven = q != rec.seq;
                        }
                        // Not in the part proven yet, and the crew log has more: decide when it is proven.
                        (None, Some((_, true))) => status = "more",
                        _ => status = "changed",
                    }
                }
                Decided::Status(s) => status = s.as_str(),
            }
            Checked {
                rec,
                status,
                head,
                progress,
                unproven,
                gap,
            }
        })
        .collect();
    // What stays kept: the lines that have not matched (a match tombstones the log, the line is spent) and whose
    // crewmate's log has not been seen again.
    let matched: std::collections::HashSet<String> = checked
        .iter()
        .filter(|c| c.status == "no_log")
        .filter_map(|c| c.rec.log.strip_prefix("crewmate:").map(str::to_string))
        .collect();
    let mut keep: Vec<String> = vec![];
    for l in known_lines {
        let spent_line = ac::deletion_id(&l).is_some_and(|id| matched.contains(&id));
        if !spent_line && !keep.contains(&l) {
            keep.push(l);
        }
    }
    Ok((
        checked,
        Deletions {
            keep,
            contradicted,
            unlisted,
            cut,
        },
    ))
}

/// What a sync leaves of the deletion lines it knows.
struct Deletions {
    /// The lines to keep for the sync that finds a log gone.
    keep: Vec<String>,
    /// Deletion lines of the crew log for crewmates whose log is still there.
    contradicted: Vec<Contradiction>,
    /// One that cannot be listed (not an id hostd writes) was found: it is said until the owner accepts everything.
    unlisted: bool,
    /// More than the list has room for: the crew log is proven only up to the first that did not fit.
    cut: bool,
}

/// A `crewmate_deleted` line as the owner accepts it: the crewmate, the `seq` and the hash of the line.
fn contradiction_of(l: &str) -> Option<Contradiction> {
    let v: Value = serde_json::from_str(l).ok()?;
    Some(Contradiction {
        id: v["id"].as_str()?.to_string(),
        seq: v["seq"].as_u64()?,
        hash: ac::hash_line(l),
    })
}

/// Where the crew log is proven to when it holds more false deletion lines than the list has `room` for: the line before
/// the first one that does not fit (`None`: they all fit). The lines in `skip` are already listed or accepted.
fn contradiction_cut(
    lines: &[String],
    pin: &Pin,
    upto: u64,
    is_alive: &impl Fn(&str) -> bool,
    skip: &[Contradiction],
    mut room: usize,
) -> Option<Pin> {
    let mut last: Option<(u64, &String)> = None;
    let mut listed: Vec<Contradiction> = vec![];
    for l in lines {
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        let Some(seq) = v["seq"].as_u64().filter(|s| *s <= upto) else {
            continue;
        };
        if v["kind"] == "crewmate_deleted"
            && v["audit_head"]["seq"].is_u64()
            && let Some(id) = v["id"].as_str().filter(|id| valid_id(id) && is_alive(id))
        {
            let c = Contradiction {
                id: id.to_string(),
                seq,
                hash: ac::hash_line(l),
            };
            if !skip.contains(&c) && !listed.contains(&c) {
                if room == 0 {
                    return Some(last.map_or_else(
                        || pin.clone(),
                        |(seq, l)| Pin {
                            log: "crew".to_string(),
                            seq,
                            hash: ac::hash_line(l),
                        },
                    ));
                }
                room -= 1;
                listed.push(c);
            }
        }
        if last.is_none_or(|(s, _)| seq > s) {
            last = Some((seq, l));
        }
    }
    None
}

/// What the answer to a verification makes of this machine's pins.
struct Judged {
    checked: Vec<Checked>,
    /// `(log, pinned seq, status, seen)` of every pin that failed, and of a deleted crewmate's log that came back.
    alerts: Vec<(String, u64, String, u64)>,
    notices: Vec<Notice>,
    /// Logs proven only part of the way for too long (or whose gap does not shrink): a sync that cannot catch up.
    behind: Vec<(String, u64)>,
    /// Deletion lines the crew log carries for crewmates whose log is still there: this sync's and the ones remembered
    /// until accepted.
    contradicted: Vec<Contradiction>,
    /// More than [`MAX_CONTRADICTED`], or one that cannot be listed: said (exit 1) until the owner accepts.
    contradicted_more: bool,
}

/// A pin dropped because the crew log says the crewmate was deleted.
struct Notice {
    log: String,
    /// The deletion names a later line of the log than the pinned one: lines never checked here went with it.
    unproven: bool,
}

impl Notice {
    fn sentence(&self) -> String {
        let id = self.log.strip_prefix("crewmate:").unwrap_or(&self.log);
        if self.unproven {
            t!("cmd_crew_audit_notice_deleted_unproven", id = id)
        } else {
            t!("cmd_crew_audit_notice_deleted", id = id)
        }
    }
}

/// Decide the pins against `answer` (the reply of a `verify`, which carried the first batch of pins and the signed
/// heads) and, when `save` is set, remember what is proven: the progress of a long proof (always: this machine checked
/// it), a deleted crewmate's pin going (the log becomes a tombstone, a notice says so), and, when nothing failed and
/// `heads`, the head of every log.
async fn judge_answer<F, Fut>(
    ask: &F,
    known: &mut ServerPins,
    answer: &Value,
    save: bool,
    heads: bool,
) -> Result<Judged>
where
    F: Fn(Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let (checked, deletions) = check_pins(
        ask,
        &known.pins.clone(),
        Some(answer),
        &known.deletions.clone(),
        &known.accepted_lines.clone(),
        &known.contradicted.clone(),
    )
    .await?;
    let mut alerts = vec![];
    for c in &checked {
        if matches!(c.status, "changed" | "shorter" | "aged_out" | "too_long") {
            alerts.push((
                c.rec.log.clone(),
                c.rec.seq,
                c.status.to_string(),
                c.rec.seen,
            ));
        }
    }
    // A log whose crewmate was deleted and that is back: not a new crewmate's.
    for l in answer["heads"].as_array().into_iter().flatten() {
        if let Some(log) = l["log"]
            .as_str()
            .filter(|log| known.gone.iter().any(|g| g == log))
        {
            alerts.push((log.to_string(), 0, "changed".to_string(), 0));
        }
    }
    // Said whether or not it is remembered: the pin of a deleted crewmate is not silently gone.
    let notices = checked
        .iter()
        .filter(|c| c.status == "no_log")
        .map(|c| Notice {
            log: c.rec.log.clone(),
            unproven: c.unproven,
        })
        .collect();
    // The contradictions found now and the ones remembered from earlier syncs: said until the owner accepts them.
    let mut contradicted: Vec<Contradiction> = known
        .contradicted
        .iter()
        .chain(&deletions.contradicted)
        .cloned()
        .collect();
    contradicted.sort();
    contradicted.dedup();
    let contradicted_more = known.contradicted_more || deletions.unlisted || deletions.cut;
    let at = now();
    let mut behind = vec![];
    if save {
        // Logs in `more`: for how long, and whether the gap to the head shrinks (see `ac::is_behind`).
        let before = std::mem::take(&mut known.behind);
        for c in checked
            .iter()
            .filter(|c| c.status == "more" && c.progress.is_some())
        {
            let prior = before.iter().find(|b| b.log == c.rec.log);
            let rec = BehindRec {
                log: c.rec.log.clone(),
                since: prior.map_or(at, |b| b.since),
                syncs: prior.map_or(1, |b| b.syncs + 1),
                gap: c.gap,
            };
            if ac::is_behind(rec.syncs, rec.since, at, rec.gap, prior.map(|b| b.gap)) {
                behind.push((rec.log.clone(), rec.gap));
            }
            known.behind.push(rec);
        }
        // What the crew log proved about deleted crewmates is kept for the sync that finds their logs gone.
        known.contradicted = contradicted.clone();
        // What is only waiting for room is not remembered: the pin stays before it, so the next sync finds it again.
        known.contradicted_more = known.contradicted_more || deletions.unlisted;
        known.deletions = deletions.keep.clone();
        let extra = known.deletions.len().saturating_sub(MAX_DELETIONS);
        known.deletions.drain(..extra);
        for c in &checked {
            match (c.status, &c.progress) {
                ("more", Some(p)) => {
                    known.pins.retain(|k| k.log != c.rec.log);
                    known.pins.push(PinRec {
                        log: p.log.clone(),
                        seq: p.seq,
                        hash: p.hash.clone(),
                        seen: c.rec.seen,
                    });
                }
                ("no_log", _) => {
                    known.pins.retain(|k| k.log != c.rec.log);
                    if !known.gone.contains(&c.rec.log) {
                        known.gone.push(c.rec.log.clone());
                    }
                }
                _ => {}
            }
        }
        if heads && alerts.is_empty() {
            let waiting = |log: &str| {
                checked
                    .iter()
                    .any(|c| c.status == "more" && c.rec.log == log)
            };
            // A log that had a pin is pinned at the head of the reply that proved it (its batch's, not the `verify`
            // answer's when it sits in a later batch); only a log nothing was proven for is taken from the answer.
            let mut now_heads: Vec<(String, ac::Head)> = checked
                .iter()
                .filter_map(|c| Some((c.rec.log.clone(), c.head.clone()?)))
                .collect();
            for h in answer["heads"].as_array().into_iter().flatten() {
                let (Some(log), Some(seq), Some(hash)) =
                    (h["log"].as_str(), h["seq"].as_u64(), h["hash"].as_str())
                else {
                    continue;
                };
                if !checked.iter().any(|c| c.rec.log == log) {
                    now_heads.push((
                        log.to_string(),
                        ac::Head {
                            seq,
                            hash: hash.to_string(),
                        },
                    ));
                }
            }
            for (log, head) in now_heads {
                if known.gone.contains(&log) || waiting(&log) {
                    continue;
                }
                known.pins.retain(|p| p.log != log);
                known.pins.push(PinRec {
                    log,
                    seq: head.seq,
                    hash: head.hash,
                    seen: now(),
                });
            }
        }
    }
    Ok(Judged {
        checked,
        alerts,
        notices,
        behind,
        contradicted,
        contradicted_more,
    })
}

/// The keys to trust for `--key`: a public key line, a file holding one, or a `SHA256:` fingerprint (then the key the
/// export itself carries, if it has that fingerprint).
fn trusted_keys(spec: Option<&str>, export_key: &str) -> Result<Vec<Vec<u8>>> {
    let Some(spec) = spec else {
        return Ok(vec![]);
    };
    if spec.starts_with("SHA256:") {
        let blob = sshsig::blob_of_line(export_key).unwrap_or_default();
        return Ok(if sshsig::fingerprint(&blob) == spec {
            vec![blob]
        } else {
            vec![]
        });
    }
    let text = if Path::new(spec).is_file() {
        std::fs::read_to_string(spec).with_context(|| spec.to_string())?
    } else {
        spec.to_string()
    };
    let mut out = vec![];
    for line in text.lines() {
        // An allowed_signers line has options before the key type.
        let at = line.find("ssh-ed25519").unwrap_or(0);
        if let Ok(b) = sshsig::blob_of_line(&line[at..]) {
            out.push(b);
        }
    }
    if out.is_empty() {
        bail!("{}", t!("cmd_crew_audit_bad_key"));
    }
    Ok(out)
}

fn check_file(file: &Path, key: Option<&str>) -> Result<ExportReport> {
    let text = std::fs::read_to_string(file).with_context(|| file.display().to_string())?;
    let header_key =
        ac::verify_export(&text, &[]).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
    let trusted = trusted_keys(key, &header_key.header.server.key)?;
    ac::verify_export(&text, &trusted).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))
}

fn verify_file(file: &Path, key: Option<&str>, json: bool) -> Result<()> {
    let r = check_file(file, key)?;
    let code = r.exit_code();
    if json {
        let mut v = serde_json::to_value(&r)?;
        v["exit"] = code.into();
        println!("{v}");
    } else {
        print_export(&r);
    }
    exit_for(code)
}

fn print_export(r: &ExportReport) {
    let s = &r.server_signature;
    let id = s.key_id.as_deref().unwrap_or("-");
    let line = match (s.valid, s.trusted) {
        (true, true) => t!("cmd_crew_audit_sig_trusted", key = id),
        (true, false) => t!("cmd_crew_audit_sig_untrusted", key = id),
        (false, _) => t!("cmd_crew_audit_sig_invalid"),
    };
    println!("{line}");
    if let Some(c) = &r.countersignature {
        let id = c.key_id.as_deref().unwrap_or("-");
        println!(
            "{}",
            if c.valid {
                t!("cmd_crew_audit_counter_valid", key = id)
            } else {
                t!("cmd_crew_audit_sig_invalid")
            }
        );
    }
    for l in &r.logs {
        print_report(&l.log, None, &l.report);
        if !l.header_matches {
            println!("  {}", t!("cmd_crew_audit_header_mismatch"));
        }
        if l.report.unverified > 0 {
            println!(
                "  {}",
                t!(
                    "cmd_crew_audit_unrecomputed",
                    n = l.report.unverified,
                    total = l.report.lines
                )
            );
        }
    }
    if r.unlisted_elisions > 0 {
        println!(
            "  {}",
            t!("cmd_crew_audit_unlisted", n = r.unlisted_elisions)
        );
    }
    if !r.header.isolated {
        println!("  {}", t!("cmd_crew_audit_exposed"));
    }
}

impl AuditExportArgs {
    async fn run(self) -> Result<()> {
        let dest = self.output.clone().unwrap_or_else(|| {
            let stem =
                transfer::default_export_name(&self.ssh_target, std::time::SystemTime::now());
            PathBuf::from(
                stem.replace("atlas-crew-", "atlas-audit-")
                    .replace(".tar.gz", ".atlas-audit"),
            )
        });
        transfer::check_output_free(&dest)?;
        let (crewmates, crew, mobile) = self.select.scope();
        let request = json!({
            "op": "export", "crewmates": crewmates, "crew": crew, "mobile": mobile,
            "since": self.since, "until": self.until, "task": self.task,
            "with_content": self.with_content, "archives": self.select.archives,
        });
        let (code, stderr) = self
            .ssh
            .remote(&self.ssh_target)
            .exec_to_file(&tool_script(&request), &dest)
            .await?;
        if code != 0 {
            let _ = std::fs::remove_file(&dest);
            bail!(transfer::explain_failure(
                &self.ssh_target,
                "audit export",
                code,
                &stderr
            ));
        }
        if let Some(key) = &self.countersign {
            countersign(&dest, key)?;
        }
        // Read it back the way a reviewer will: the key it carries is the one just made over ssh.
        let text = std::fs::read_to_string(&dest)?;
        let probe = ac::verify_export(&text, &[])
            .map_err(|e| anyhow::anyhow!("{}: {e}", dest.display()))?;
        let blob = sshsig::blob_of_line(&probe.header.server.key)?;
        let r = ac::verify_export(&text, &[blob])?;
        if self.json {
            println!(
                "{}",
                json!({"file": dest, "key_id": probe.header.server.key_id, "exit": r.exit_code(), "logs": r.logs.len()})
            );
        } else {
            println!(
                "\x1b[32m✓\x1b[0m {}",
                t!(
                    "cmd_crew_audit_exported",
                    target = self.ssh_target.as_str(),
                    path = dest.display().to_string()
                )
            );
            print_export(&r);
            println!(
                "  {}",
                t!(
                    "cmd_crew_audit_verify_elsewhere",
                    path = dest.display().to_string()
                )
            );
        }
        exit_for(r.exit_code())
    }
}

/// Append the owner's own signature over the same bytes the server signed.
fn countersign(file: &Path, key: &Path) -> Result<()> {
    let text = std::fs::read_to_string(file)?;
    let split = ac::split_export(&text).with_context(|| t!("cmd_crew_audit_no_signature"))?;
    let dir = tempfile::tempdir()?;
    let body = dir.path().join("body");
    std::fs::write(&body, split.body)?;
    let st = std::process::Command::new("ssh-keygen") // i18n-ignore: program name
        .args(["-Y", "sign", "-n", ac::NS_EXPORT, "-f"])
        .arg(key)
        .arg(&body)
        .status()
        .context("ssh-keygen")?; // i18n-ignore: program name
    if !st.success() {
        bail!(
            "{}",
            t!(
                "cmd_crew_audit_cannot_sign",
                key = key.display().to_string()
            )
        );
    }
    let sig = std::fs::read_to_string(dir.path().join("body.sig"))?;
    let mut f = std::fs::OpenOptions::new().append(true).open(file)?;
    std::io::Write::write_all(&mut f, sig.as_bytes())?;
    Ok(())
}

impl KeyArgs {
    async fn run(self) -> Result<()> {
        let answer = ask(
            self.ssh,
            &self.ssh_target,
            &json!({"op": "key", "rotate": self.rotate}),
            "audit key",
        )
        .await?;
        let (id, public) = (
            answer["key_id"].as_str().unwrap_or(""),
            answer["public"].as_str().unwrap_or(""),
        );
        let path = pin_path();
        let mut pins = load_pins(&path);
        let known = pins.servers.entry(self.ssh_target.clone()).or_default();
        let changed = !known.key_id.is_empty() && known.key_id != id;
        if known.key_id.is_empty() || self.rotate {
            known.key_id = id.to_string();
            save_pins(&path, &pins)?;
        }
        if self.json {
            println!("{answer}");
        } else if self.allowed_signers {
            let blob = public
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ");
            // i18n-ignore: machine output (an allowed_signers line)
            println!("atlas-crew namespaces=\"{}\" {blob}", ac::NS_EXPORT);
        } else {
            println!("{id}\n{public}");
            if changed && !self.rotate {
                println!(
                    "\x1b[31m!\x1b[0m {}",
                    t!("cmd_crew_audit_key_changed", old = "", new = id)
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/audit")
            .join(name)
    }

    fn scope(args: &[&str]) -> (Option<Vec<String>>, bool, bool) {
        #[derive(clap::Parser)]
        struct W {
            #[command(flatten)]
            s: Selection,
        }
        let w = <W as clap::Parser>::parse_from(std::iter::once("w").chain(args.iter().copied()));
        w.s.scope()
    }

    #[test]
    fn nothing_selected_is_every_log_and_a_selection_is_only_what_was_named() {
        assert_eq!(scope(&[]), (None, true, true));
        assert_eq!(scope(&["--crew"]), (Some(vec![]), true, false));
        assert_eq!(scope(&["--mobile"]), (Some(vec![]), false, true));
        assert_eq!(
            scope(&["--crewmate", "a", "--crewmate", "b"]),
            (Some(vec!["a".into(), "b".into()]), false, false)
        );
    }

    #[test]
    fn the_request_reaches_the_server_as_one_quoted_argument() {
        let s = tool_script(&json!({"op": "verify", "crewmates": ["x'; rm -rf /; '"]}));
        // The whole request is one single-quoted word fed to printf, so an id can never run as shell.
        assert!(s.contains("printf %s '{"), "{s}");
        assert!(s.contains("hostd --audit-tool"), "{s}");
        assert!(!s.contains("x'; rm"), "{s}");
    }

    // The fixture is the real exporter's file: a reviewer with only its server's public key verifies it.
    #[test]
    fn an_export_file_verifies_offline_with_the_key_in_any_of_its_three_spellings() {
        let file = fixture("export.atlas-audit");
        let signers = fixture("allowed_signers");
        // An allowed_signers line (options before the key type), a bare key, and the fingerprint.
        let line = std::fs::read_to_string(&signers).unwrap();
        let key = line.trim().to_string();
        assert_eq!(
            check_file(&file, Some(signers.to_str().unwrap()))
                .unwrap()
                .exit_code(),
            0
        );
        let bare = key[key.find("ssh-ed25519").unwrap()..].to_string();
        assert_eq!(check_file(&file, Some(&bare)).unwrap().exit_code(), 0);
        let id = check_file(&file, None)
            .unwrap()
            .server_signature
            .key_id
            .unwrap();
        assert_eq!(check_file(&file, Some(&id)).unwrap().exit_code(), 0);
        // No key: valid and not trusted. Another key: the same.
        assert_eq!(check_file(&file, None).unwrap().exit_code(), 4);
        assert_eq!(
            check_file(&file, Some("SHA256:other")).unwrap().exit_code(),
            4
        );
        assert!(check_file(&file, Some("not a key")).is_err());
    }

    fn proof_fixture() -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../testdata/crew/crew_audit_proof.json"),
            )
            .unwrap(),
        )
        .unwrap()
    }

    async fn judged(pin: &Pin, reply: &Value) -> ac::PinStatus {
        match decide_pin(pin, reply, &mut 0, |_| async { Ok(json!({"pins": []})) })
            .await
            .unwrap()
            .0
        {
            Decided::Status(s) => s,
            Decided::Progress(p) => panic!("proven only up to {}", p.seq),
        }
    }

    // M2: the pin is judged by the lines, not by the server's word.
    #[tokio::test]
    async fn a_pin_is_judged_from_the_proof_and_a_server_saying_ok_is_not_believed() {
        let proof = proof_fixture();
        let pin = Pin {
            log: "crew".into(),
            seq: proof["pin"]["seq"].as_u64().unwrap(),
            hash: proof["pin"]["hash"].as_str().unwrap().into(),
        };
        let heads =
            json!([{"log": "crew", "seq": proof["head"]["seq"], "hash": proof["head"]["hash"]}]);
        let reply = |status: &str, p: Value| json!({"heads": heads, "pins": [{"log": "crew", "seq": pin.seq, "status": status, "proof": p}]});
        let ok = reply("ok", json!({"lines": proof["lines"], "truncated": false}));
        assert_eq!(judged(&pin, &ok).await, ac::PinStatus::Ok);
        // One line of the proof edited, the server still says ok: changed.
        let mut lines = proof["lines"].as_array().unwrap().clone();
        lines[1] = json!(lines[1].as_str().unwrap().replacen(
            "\"kind\":",
            "\"kind\":\"x\",\"k2\":",
            1
        ));
        let bad = reply("ok", json!({"lines": lines, "truncated": false}));
        assert_eq!(judged(&pin, &bad).await, ac::PinStatus::Changed);
        assert_eq!(
            judged(&pin, &reply("aged_out", Value::Null)).await,
            ac::PinStatus::AgedOut
        );
        // N1: a pin the server leaves out, or a log with no head, is a change; so is an ok with nothing behind it.
        let left_out = json!({"heads": heads, "pins": []});
        assert_eq!(judged(&pin, &left_out).await, ac::PinStatus::Changed);
        let no_head = json!({"heads": [], "pins": [{"log": "crew", "seq": pin.seq, "status": "ok", "proof": Value::Null}]});
        assert_eq!(judged(&pin, &no_head).await, ac::PinStatus::Changed);
        assert_eq!(
            judged(&pin, &reply("ok", Value::Null)).await,
            ac::PinStatus::Changed
        );
    }

    /// A chain of `n` lines the way the writer leaves it, and a reply that carries its first page for a pin at line 1.
    fn long_chain(n: usize) -> (Vec<String>, Pin, Value) {
        let mut lines: Vec<String> = vec![];
        let mut prev = "0".repeat(64);
        for i in 1..=n {
            let l = json!({"kind": "k", "seq": i, "prev_hash": prev}).to_string();
            prev = ac::hash_line(&l);
            lines.push(l);
        }
        let pin = Pin {
            log: "crew".into(),
            seq: 1,
            hash: ac::hash_line(&lines[0]),
        };
        let heads = json!([{"log": "crew", "seq": n, "hash": ac::hash_line(&lines[n - 1])}]);
        let reply = |page: usize, from: usize| {
            let end = (from + page).min(n);
            json!({"heads": heads, "pins": [{"log": "crew", "seq": from + 1, "status": "ok",
                "proof": {"lines": &lines[from..end], "truncated": end < n}}]})
        };
        let first = reply(ac::PROOF_MAX_LINES, 0);
        (lines, pin, first)
    }

    // N3: a proof of several pages is read page by page, each asked for with the last line of the one before.
    #[tokio::test]
    async fn a_proof_over_several_pages_is_followed_to_the_head() {
        let n = 1000;
        let (lines, pin, first) = long_chain(n);
        let asked = std::sync::Mutex::new(vec![]);
        let page = ac::PROOF_MAX_LINES;
        let (status, seen) = decide_pin(&pin, &first, &mut 0, |next| {
            asked.lock().unwrap().push(next.seq);
            let from = (next.seq - 1) as usize;
            let end = (from + page).min(n);
            let reply = json!({"pins": [{"log": "crew", "seq": next.seq, "status": "ok",
                "proof": {"lines": &lines[from..end], "truncated": end < n}}]});
            async move { Ok(reply) }
        })
        .await
        .unwrap();
        assert_eq!(status, Decided::Status(ac::PinStatus::Ok));
        assert_eq!(asked.lock().unwrap().first(), Some(&(page as u64)));
        assert!(seen.len() >= n);
    }

    // R5-1: a server that answers short pages, saying there is more, gets no progress out of this machine.
    #[tokio::test]
    async fn a_server_that_answers_one_line_pages_is_too_long_not_progress() {
        let (lines, pin, _) = long_chain(1000);
        let heads = json!([{"log": "crew", "seq": 1000, "hash": ac::hash_line(&lines[999])}]);
        let crawl = |from: usize| {
            json!({"heads": heads, "pins": [{"log": "crew", "seq": from + 1, "status": "ok",
                "proof": {"lines": &lines[from..from + 5], "truncated": true}}]})
        };
        let (d, _) = decide_pin(&pin, &crawl(0), &mut 0, |_| async { unreachable!() })
            .await
            .unwrap();
        assert_eq!(d, Decided::Status(ac::PinStatus::TooLong));
    }

    // L: one sync reads a bounded total across logs: past it, a log that is not done goes to `more` after its first page.
    #[tokio::test]
    async fn once_the_syncs_total_is_spent_the_next_log_stops_after_its_first_page() {
        let (_, pin, first) = long_chain(2000);
        let mut spent = ac::PROOF_MAX_SYNC_BYTES + 1;
        let (d, _) = decide_pin(&pin, &first, &mut spent, |_| async { unreachable!() })
            .await
            .unwrap();
        assert!(matches!(d, Decided::Progress(p) if p.seq == ac::PROOF_MAX_LINES as u64));
    }

    // ── against the real `--audit-tool` over a hostd directory ───────────────────────────────────────────────

    /// A chained log on disk, the way the writer leaves it: each line names the hash of the one before.
    struct Chained {
        path: PathBuf,
        lines: Vec<String>,
    }

    impl Chained {
        fn new(path: PathBuf) -> Self {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            Self {
                path,
                lines: vec![],
            }
        }

        fn push(&mut self, kind: &str, extra: Value) {
            let prev = self
                .lines
                .last()
                .map_or("0".repeat(64), |l| ac::hash_line(l));
            let mut v = json!({"ts": 1_700_000_000 + self.lines.len(), "kind": kind,
                               "seq": self.lines.len() + 1, "prev_hash": prev});
            for (k, x) in extra.as_object().into_iter().flatten() {
                v[k] = x.clone();
            }
            self.lines.push(v.to_string());
            std::fs::write(&self.path, format!("{}\n", self.lines.join("\n"))).unwrap();
        }

        /// `n` more lines in one write.
        fn bulk(&mut self, n: usize) {
            for _ in 0..n {
                let prev = self
                    .lines
                    .last()
                    .map_or("0".repeat(64), |l| ac::hash_line(l));
                self.lines.push(
                    json!({"ts": 1_700_000_000, "kind": "k", "seq": self.lines.len() + 1, "prev_hash": prev})
                        .to_string(),
                );
            }
            std::fs::write(&self.path, format!("{}\n", self.lines.join("\n"))).unwrap();
        }

        fn head(&self) -> Value {
            json!({"seq": self.lines.len(), "hash": ac::hash_line(self.lines.last().unwrap())})
        }
    }

    fn clone_parts(m: &(String, Chained)) -> (String, Chained) {
        (
            m.0.clone(),
            Chained {
                path: m.1.path.clone(),
                lines: m.1.lines.clone(),
            },
        )
    }

    struct Hostd {
        dir: tempfile::TempDir,
        crew: Chained,
        mates: Vec<(String, Chained)>,
    }

    impl Hostd {
        fn new(mates: usize) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut crew = Chained::new(dir.path().join("crew-audit.jsonl"));
            for _ in 0..3 {
                crew.push("paused", json!({}));
            }
            let mates = (0..mates)
                .map(|i| {
                    let id = format!("m{i:03}");
                    let cdir = dir.path().join("crew").join(&id);
                    std::fs::create_dir_all(&cdir).unwrap();
                    std::fs::write(
                        cdir.join("crewmate.json"),
                        json!({"id": id, "name": id, "role": "r", "agent": "claude", "mode": "ask", "created_at": 1})
                            .to_string(),
                    )
                    .unwrap();
                    let mut log = Chained::new(cdir.join("audit.jsonl"));
                    for _ in 0..3 {
                        log.push("tool_call", json!({"crewmate_id": id}));
                    }
                    (id, log)
                })
                .collect();
            Self { dir, crew, mates }
        }

        /// A crewmate the store lists, with a log of three lines.
        fn enroll(&self, id: &str) -> Chained {
            let cdir = self.dir.path().join("crew").join(id);
            std::fs::create_dir_all(&cdir).unwrap();
            std::fs::write(
                cdir.join("crewmate.json"),
                json!({"id": id, "name": id, "role": "r", "agent": "claude", "mode": "ask", "created_at": 1})
                    .to_string(),
            )
            .unwrap();
            let mut log = Chained::new(cdir.join("audit.jsonl"));
            for _ in 0..3 {
                log.push("tool_call", json!({"crewmate_id": id}));
            }
            log
        }

        /// One request to the real tool, as `hostd --audit-tool` takes it.
        fn tool(&self) -> impl Fn(Value) -> std::future::Ready<Result<Value>> + '_ {
            move |req: Value| {
                std::future::ready(
                    atlas_host::crew::audit_tool::run(self.dir.path(), &req.to_string())
                        .and_then(|out| serde_json::from_str(&out).map_err(Into::into)),
                )
            }
        }

        /// The pins a first look makes: the head of every log.
        fn pin_everything(&self) -> Vec<PinRec> {
            let first = self.tool()(json!({"op": "verify"})).into_inner().unwrap();
            first["heads"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| PinRec {
                    log: h["log"].as_str().unwrap().into(),
                    seq: h["seq"].as_u64().unwrap(),
                    hash: h["hash"].as_str().unwrap().into(),
                    seen: 1,
                })
                .collect()
        }

        fn grow(&mut self) {
            self.crew.push("resumed", json!({}));
            for (id, log) in &mut self.mates {
                log.push("tool_call", json!({"crewmate_id": id}));
            }
        }
    }

    /// Edit the third line of a log: the one the first look pinned (every log had three then).
    fn tamper_pinned_line(path: &Path) {
        let text = std::fs::read_to_string(path).unwrap();
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines[2] = lines[2].replacen("tool_call", "tool_calls", 1);
        std::fs::write(path, format!("{}\n", lines.join("\n"))).unwrap();
    }

    async fn statuses(h: &Hostd, pins: &[PinRec]) -> Vec<(String, &'static str)> {
        let ask = h.tool();
        // What a `verify` sends: the first batch of pins along with the request.
        let first = ask(json!({"op": "verify", "pins": pins.iter().take(BATCH).map(PinRec::pin).collect::<Vec<_>>()}))
            .into_inner()
            .unwrap();
        check_pins(&ask, pins, Some(&first), &[], &[], &[])
            .await
            .unwrap()
            .0
            .into_iter()
            .map(|c| (c.rec.log, c.status))
            .collect()
    }

    // R3-1: more than one batch of pins, decided from what the real tool answers (heads included).
    #[tokio::test]
    async fn every_pin_of_every_batch_is_decided_from_the_real_tools_answer() {
        let mut h = Hostd::new(70);
        let pins = h.pin_everything();
        assert!(pins.len() > BATCH, "{} pins", pins.len());
        h.grow();
        let all = statuses(&h, &pins).await;
        assert_eq!(all.len(), pins.len());
        assert!(all.iter().all(|(_, s)| *s == "ok"), "{all:?}");
        // An edit in a log of the second batch is found there too.
        let (_, log) = h.mates.last().unwrap();
        tamper_pinned_line(&log.path);
        let bad: Vec<_> = statuses(&h, &pins)
            .await
            .into_iter()
            .filter(|(_, s)| *s != "ok")
            .collect();
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert_eq!(bad[0].1, "changed");
    }

    // R3-1 and R3-3: accept records on the server, and pins the head it showed.
    #[tokio::test]
    async fn accept_records_on_the_server_pins_the_shown_head_and_keeps_the_other_pins() {
        let mut h = Hostd::new(70);
        let mut known = ServerPins {
            pins: h.pin_everything(),
            ..Default::default()
        };
        h.grow();
        let (id, log) = h.mates.last().unwrap();
        let target = format!("crewmate:{id}");
        tamper_pinned_line(&log.path);
        let text = std::fs::read_to_string(&log.path).unwrap();
        let held = known.pins.len();
        let n = accept_flow(&h.tool(), &mut known, &[], true).await.unwrap();
        assert_eq!(n, Some(1));
        assert_eq!(known.pins.len(), held, "no pin was dropped");
        let head = text.lines().count();
        let p = known.pins.iter().find(|p| p.log == target).unwrap();
        assert_eq!(p.seq as usize, head, "the shown head");
        // The server has the record, in its crew log.
        let crew = std::fs::read_to_string(&h.crew.path).unwrap();
        assert!(
            crew.contains("audit_history_accepted") && crew.contains(&target),
            "{crew}"
        );
        // And every pin holds now.
        let after = statuses(&h, &known.pins).await;
        assert!(after.iter().all(|(_, s)| *s == "ok"), "{after:?}");
        assert_eq!(
            accept_flow(&h.tool(), &mut known, &[], true).await.unwrap(),
            None
        );
    }

    // R3-2: a deletion line the crew user wrote does not make a pin go.
    #[tokio::test]
    async fn a_forged_deletion_does_not_drop_a_pin_and_a_log_that_comes_back_is_a_change() {
        let mut h = Hostd::new(3);
        let pins = h.pin_everything();
        let (id, log) = clone_parts(&h.mates[1]);
        let pin = pins
            .iter()
            .find(|p| p.log == format!("crewmate:{id}"))
            .unwrap()
            .clone();
        // The crewmate's directory is moved away and a deletion that names another line is appended to the crew log.
        let moved = h.dir.path().join("moved");
        std::fs::rename(h.dir.path().join("crew").join(&id), &moved).unwrap();
        h.crew.push(
            "crewmate_deleted",
            json!({"id": id, "audit_head": {"seq": pin.seq, "hash": "e".repeat(64)}}),
        );
        let forged = statuses(&h, &pins).await;
        assert_eq!(
            forged.iter().find(|(l, _)| *l == pin.log).map(|(_, s)| *s),
            Some("changed"),
            "{forged:?}"
        );
        // An honest deletion names the last line of that log: the pin may go.
        let mut honest = Hostd::new(3);
        let pins = honest.pin_everything();
        let (id, log2) = clone_parts(&honest.mates[1]);
        let pin = pins
            .iter()
            .find(|p| p.log == format!("crewmate:{id}"))
            .unwrap()
            .clone();
        std::fs::remove_dir_all(honest.dir.path().join("crew").join(&id)).unwrap();
        honest.crew.push(
            "crewmate_deleted",
            json!({"id": id, "audit_head": log2.head()}),
        );
        let ok = statuses(&honest, &pins).await;
        assert_eq!(
            ok.iter().find(|(l, _)| *l == pin.log).map(|(_, s)| *s),
            Some("no_log"),
            "{ok:?}"
        );
        let _ = log;
    }

    // The deleted crewmate's log is back: a tombstone makes that a change to accept.
    #[tokio::test]
    async fn a_deleted_crewmates_log_that_reappears_is_listed_by_accept() {
        let h = Hostd::new(2);
        let mut known = ServerPins {
            pins: vec![],
            gone: vec![format!("crewmate:{}", h.mates[0].0)],
            ..Default::default()
        };
        assert_eq!(
            accept_flow(&h.tool(), &mut known, &[], true).await.unwrap(),
            Some(1)
        );
        assert!(known.gone.is_empty());
        assert!(
            known
                .pins
                .iter()
                .any(|p| p.log == format!("crewmate:{}", h.mates[0].0))
        );
    }

    /// One `atlas crew audit verify` against the real tool: the pins are decided and what is proven is remembered.
    async fn sync(h: &Hostd, known: &mut ServerPins) -> Judged {
        let ask = h.tool();
        let first = ask(json!({"op": "verify",
            "pins": known.pins.iter().take(BATCH).map(PinRec::pin).collect::<Vec<_>>()}))
        .into_inner()
        .unwrap();
        judge_answer(&ask, known, &first, true, true).await.unwrap()
    }

    // #1169: a pin decided in a later batch is the head of that batch's own reply, never one the `verify` answer named.
    #[tokio::test]
    async fn a_pin_of_a_later_batch_is_the_head_its_own_batch_proved() {
        let mut h = Hostd::new(70);
        let mut known = ServerPins {
            pins: h.pin_everything(),
            ..Default::default()
        };
        assert!(known.pins.len() > BATCH);
        h.grow();
        let target = known.pins.last().unwrap().log.clone();
        let forged = "f".repeat(64);
        let real = h.tool();
        // A server that shows a head nobody proved for that log in the `verify` answer and the honest one in the proof.
        let ask = |req: Value| {
            let mut out = real(req.clone()).into_inner();
            if req["op"] == "verify"
                && let Ok(v) = out.as_mut()
            {
                for head in v["heads"].as_array_mut().into_iter().flatten() {
                    if head["log"] == target.as_str() {
                        head["hash"] = json!(forged);
                    }
                }
            }
            std::future::ready(out)
        };
        let first = ask(json!({"op": "verify",
            "pins": known.pins.iter().take(BATCH).map(PinRec::pin).collect::<Vec<_>>()}))
        .await
        .unwrap();
        let proven = real(json!({"op": "proof", "pins": [known.pins.last().unwrap().pin()]}))
            .into_inner()
            .unwrap();
        let honest = head_of(&proven, &target).unwrap();
        let judged = judge_answer(&ask, &mut known, &first, true, true)
            .await
            .unwrap();
        assert!(judged.alerts.is_empty(), "{:?}", judged.alerts);
        let pin = known.pins.iter().find(|p| p.log == target).unwrap();
        assert_eq!(
            (pin.seq, pin.hash.as_str()),
            (honest.seq, honest.hash.as_str())
        );
        assert!(
            known.pins.iter().all(|p| p.hash != forged),
            "{:?}",
            known.pins
        );
    }

    // R4-1: the CLI's own flow makes the tombstone: a deleted crewmate's pin goes with a notice, and a log of that
    // name that comes back is a change, never pinned in silence.
    #[tokio::test]
    async fn a_deleted_crewmate_leaves_a_notice_and_a_tombstone_and_a_log_that_returns_is_a_change()
    {
        let mut h = Hostd::new(3);
        let mut known = ServerPins::default();
        assert!(sync(&h, &mut known).await.alerts.is_empty());
        let (id, log) = clone_parts(&h.mates[1]);
        let target = format!("crewmate:{id}");
        assert!(known.pins.iter().any(|p| p.log == target));
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&id)).unwrap();
        h.crew.push(
            "crewmate_deleted",
            json!({"id": id, "audit_head": log.head()}),
        );
        let j = sync(&h, &mut known).await;
        assert!(j.alerts.is_empty(), "{:?}", j.alerts);
        assert_eq!(j.notices.len(), 1);
        assert_eq!(
            (j.notices[0].log.as_str(), j.notices[0].unproven),
            (target.as_str(), false)
        );
        assert!(j.notices[0].sentence().contains(&id));
        assert_eq!(known.gone, std::slice::from_ref(&target));
        assert!(!known.pins.iter().any(|p| p.log == target));
        // The log of that name is back, rewritten.
        h.enroll(&id);
        let j = sync(&h, &mut known).await;
        assert!(
            j.alerts.iter().any(|a| a.0 == target && a.2 == "changed"),
            "{:?}",
            j.alerts
        );
        assert!(
            !known.pins.iter().any(|p| p.log == target),
            "not pinned in silence"
        );
    }

    // The deletion names a later line than the pinned one: the notice says lines were never checked.
    #[tokio::test]
    async fn a_deletion_after_lines_this_machine_never_saw_says_so() {
        let mut h = Hostd::new(2);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        h.grow();
        let (id, log) = clone_parts(&h.mates[0]);
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&id)).unwrap();
        h.crew.push(
            "crewmate_deleted",
            json!({"id": id, "audit_head": log.head()}),
        );
        let j = sync(&h, &mut known).await;
        assert!(j.alerts.is_empty(), "{:?}", j.alerts);
        assert_eq!(j.notices.len(), 1);
        assert!(j.notices[0].unproven);
        assert!(j.notices[0].sentence().contains("never checked"));
    }

    // R4-2: a history far past the pin is proven over a few syncs, each keeping what it proved, with no Accept.
    #[tokio::test]
    async fn a_log_twenty_thousand_lines_past_the_pin_is_proven_over_a_few_syncs() {
        let mut h = Hostd::new(0);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        let pin = |k: &ServerPins| k.pins.iter().find(|p| p.log == "crew").unwrap().seq;
        assert_eq!(pin(&known), 3);
        h.crew.bulk(20_000);
        let mut syncs = 0;
        while pin(&known) < 20_003 {
            syncs += 1;
            assert!(syncs <= 6, "stuck at {}", pin(&known));
            let before = pin(&known);
            let j = sync(&h, &mut known).await;
            assert!(j.alerts.is_empty(), "sync {syncs}: {:?}", j.alerts);
            assert!(pin(&known) > before, "sync {syncs} made no progress");
        }
        assert!((2..=4).contains(&syncs), "{syncs} syncs");
    }

    // R5-2: a deletion found in the lines proven so far is an answer even while the crew log is only proven part of the
    // way, so a real deletion far behind a long crew log is a notice, not a change.
    #[tokio::test]
    async fn a_deletion_in_the_part_of_the_crew_log_proven_so_far_answers_the_no_log_while_it_is_still_more()
     {
        let mut h = Hostd::new(2);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        let (id, log) = clone_parts(&h.mates[0]);
        let target = format!("crewmate:{id}");
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&id)).unwrap();
        h.crew.push(
            "crewmate_deleted",
            json!({"id": id, "audit_head": log.head()}),
        );
        h.crew.bulk(20_000);
        let first = sync(&h, &mut known).await;
        assert!(
            first
                .checked
                .iter()
                .any(|c| c.rec.log == "crew" && c.status == "more")
        );
        assert!(
            first.alerts.is_empty(),
            "a real deletion is not a change: {:?}",
            first.alerts
        );
        assert_eq!(first.notices.len(), 1);
        assert_eq!(first.notices[0].log, target);
        assert!(known.gone.contains(&target));
        // The line matched: it is spent, not kept for a later disappearance.
        assert!(known.deletions.is_empty(), "{:?}", known.deletions);
        // The crew log catches up without a word about it.
        let second = sync(&h, &mut known).await;
        assert!(second.alerts.is_empty(), "{:?}", second.alerts);
    }

    // R5-1: a writer that outpaces the syncs leaves the log in `more`, and a chip says so; the run does not look verified.
    #[tokio::test]
    async fn a_writer_that_outpaces_the_syncs_is_called_behind_not_silent() {
        let mut h = Hostd::new(0);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        let mut behind = vec![];
        for round in 1..=3 {
            h.crew.bulk(20_000);
            let j = sync(&h, &mut known).await;
            assert!(j.alerts.is_empty());
            assert!(
                j.checked.iter().any(|c| c.status == "more"),
                "round {round}"
            );
            behind = j.behind;
            if round == 1 {
                assert!(behind.is_empty(), "one sync behind is not yet news");
            }
        }
        assert!(
            behind.iter().any(|(l, gap)| l == "crew" && *gap > 0),
            "{behind:?}"
        );
    }

    // R6-1: a deletion planted while the crewmate's log is alive is not kept, is said, and cannot answer a later no_log.
    #[tokio::test]
    async fn a_deletion_planted_while_the_log_is_alive_is_not_kept_and_is_said() {
        let mut h = Hostd::new(2);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        let (id, _) = clone_parts(&h.mates[0]);
        let target = format!("crewmate:{id}");
        h.crew.push(
            "crewmate_deleted",
            json!({"id": id, "audit_head": {"seq": 999_999, "hash": "f".repeat(64)}}),
        );
        let j = sync(&h, &mut known).await;
        assert_eq!(ids(&j.contradicted), [id.as_str()]);
        assert!(
            known.deletions.is_empty(),
            "not kept: {:?}",
            known.deletions
        );
        // Months later its directory goes: the planted line must not make that a deletion.
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&id)).unwrap();
        let j = sync(&h, &mut known).await;
        assert!(j.notices.is_empty(), "no deletion notice");
        assert!(
            j.alerts.iter().any(|a| a.0 == target && a.2 == "changed"),
            "{:?}",
            j.alerts
        );
    }

    fn ids(c: &[Contradiction]) -> Vec<&str> {
        c.iter().map(|c| c.id.as_str()).collect()
    }

    /// A crewmate the crew log wrongly calls deleted, after a first sync that pinned everything.
    async fn planted(h: &mut Hostd, known: &mut ServerPins) -> String {
        sync(h, known).await;
        let (id, _) = clone_parts(&h.mates[0]);
        h.crew.push(
            "crewmate_deleted",
            json!({"id": id, "audit_head": {"seq": 999_999, "hash": "f".repeat(64)}}),
        );
        id
    }

    // #1054: the planted line is proven in one sync only; the contradiction outlives it, and every later verify says
    // so (and fails) until the owner accepts it. Accepting records the line and the pin proven here, replaces no pin and
    // leaves the accepted line quiet when the next proof reaches it again.
    #[tokio::test]
    async fn a_contradicted_deletion_stays_an_alert_until_it_is_accepted_and_replaces_no_pin() {
        let mut h = Hostd::new(2);
        let mut known = ServerPins::default();
        let id = planted(&mut h, &mut known).await;
        let target = format!("crewmate:{id}");
        let first = sync(&h, &mut known).await;
        assert_eq!(ids(&first.contradicted), [id.as_str()]);
        for _ in 0..2 {
            let again = sync(&h, &mut known).await;
            assert_eq!(ids(&again.contradicted), [id.as_str()]);
            assert_eq!(known.contradicted.len(), 1, "one line, one record");
            assert_eq!(
                pin_exit(0, !again.contradicted.is_empty(), &again.checked),
                1
            );
        }
        // An unrelated log selection leaves it alone.
        let other = format!("crewmate:{}", h.mates[1].0);
        assert_eq!(
            accept_flow(&h.tool(), &mut known, &[other], true)
                .await
                .unwrap(),
            None
        );
        assert_eq!(known.contradicted.len(), 1);
        let pins_before = known.pins.clone();
        let proven = pins_before
            .iter()
            .find(|p| p.log == target)
            .unwrap()
            .clone();
        assert_eq!(
            accept_flow(&h.tool(), &mut known, &[], true).await.unwrap(),
            Some(1)
        );
        assert!(known.contradicted.is_empty());
        let same: Vec<_> = known
            .pins
            .iter()
            .map(|p| (&p.log, p.seq, &p.hash))
            .collect();
        let before: Vec<_> = pins_before
            .iter()
            .map(|p| (&p.log, p.seq, &p.hash))
            .collect();
        assert_eq!(same, before, "accepting a contradiction replaces no pin");
        let crew = std::fs::read_to_string(&h.crew.path).unwrap();
        let rec: Value = serde_json::from_str(
            crew.lines()
                .rfind(|l| l.contains("audit_history_accepted"))
                .expect("the server records who accepted it"),
        )
        .unwrap();
        assert_eq!(rec["reason"], "contradicted");
        assert_eq!(rec["log"], target.as_str());
        assert_eq!(rec["pinned_seq"], proven.seq);
        assert_eq!(rec["new_head"]["hash"], proven.hash.as_str());
        // The next proof starts at the crew pin, which can be the accepted line itself: not said again.
        for _ in 0..2 {
            let after = sync(&h, &mut known).await;
            assert!(after.contradicted.is_empty(), "{:?}", after.contradicted);
            assert!(after.alerts.is_empty(), "{:?}", after.alerts);
        }
    }

    // #1054 security review: the server answers the pin check honestly and lies about everything else (another head for
    // a seq-0 proof, no head, a refused record). Accepting must not pin what it names, drop the pin, or clear the alert
    // when nothing was recorded.
    #[tokio::test]
    async fn accepting_a_contradiction_never_trusts_a_head_the_server_names_and_needs_the_record() {
        let mut h = Hostd::new(2);
        let mut known = ServerPins::default();
        let id = planted(&mut h, &mut known).await;
        sync(&h, &mut known).await;
        let pins_before = known.pins.clone();
        let tool = h.tool();
        // A seq-0 proof answers with a forged head, or with none.
        for forged in [true, false] {
            let lying = |req: Value| {
                let zero = req["op"] == "proof" && req["pins"][0]["seq"] == 0;
                if zero {
                    let head =
                        json!({"log": format!("crewmate:{id}"), "seq": 7, "hash": "c".repeat(64)});
                    return std::future::ready(Ok(
                        json!({"heads": if forged { vec![head] } else { vec![] }, "pins": []}),
                    ));
                }
                // And it takes whatever it is told to record.
                if req["op"] == "accept" {
                    return std::future::ready(Ok(json!({})));
                }
                tool(req)
            };
            let mut k = ServerPins {
                pins: known.pins.clone(),
                contradicted: known.contradicted.clone(),
                ..Default::default()
            };
            assert_eq!(
                accept_flow(&lying, &mut k, &[], true).await.unwrap(),
                Some(1)
            );
            assert_eq!(k.pins.len(), pins_before.len());
            for p in &pins_before {
                assert!(
                    k.pins
                        .iter()
                        .any(|q| q.log == p.log && q.seq == p.seq && q.hash == p.hash),
                    "pin of {} was replaced or dropped",
                    p.log
                );
            }
        }
        // The server cannot record it: the alert stays, the pins too, and the others are not stopped.
        let refusing = |req: Value| {
            if req["op"] == "accept" && req["reason"] == "contradicted" {
                return std::future::ready(Err(anyhow::anyhow!("refused")));
            }
            tool(req)
        };
        let mut k = ServerPins {
            pins: known.pins.clone(),
            contradicted: known.contradicted.clone(),
            ..Default::default()
        };
        assert_eq!(
            accept_flow(&refusing, &mut k, &[], true).await.unwrap(),
            Some(0)
        );
        assert_eq!(k.contradicted, known.contradicted);
        assert!(k.accepted_lines.is_empty());
        assert_eq!(k.pins.len(), pins_before.len());
    }

    // A crewmate with no proven pin on this machine is accepted by the line alone, and the server takes that only for a
    // log it does not have: while the crewmate's log is there it is refused and the alert stays.
    #[tokio::test]
    async fn a_contradiction_without_a_proven_pin_is_refused_while_its_log_is_there() {
        let mut h = Hostd::new(1);
        let mut known = ServerPins::default();
        let id = planted(&mut h, &mut known).await;
        sync(&h, &mut known).await;
        known.pins.retain(|p| p.log != format!("crewmate:{id}"));
        assert_eq!(
            accept_flow(&h.tool(), &mut known, &[], true).await.unwrap(),
            Some(0)
        );
        assert_eq!(known.contradicted.len(), 1);
        assert!(known.accepted_lines.is_empty());
    }

    // #1054 security review round 3 (S1): a listed contradiction whose crewmate then really went away (its log is gone and
    // its pin dropped) is accepted by the line alone. Held lines were stuck for good, and a full list left no room, so
    // the crew proof stopped at the next line and a later removal of another log read as `more`, not `changed`.
    #[tokio::test]
    async fn a_listed_contradiction_of_a_crewmate_that_is_gone_can_be_accepted_and_the_proof_moves_again()
     {
        let mut h = Hostd::new(3);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        let (x, xlog) = clone_parts(&h.mates[0]);
        let (z, _) = clone_parts(&h.mates[1]);
        let (y, _) = clone_parts(&h.mates[2]);
        // A full list of lines for X, while its log is there.
        for _ in 0..MAX_CONTRADICTED {
            h.crew.push(
                "crewmate_deleted",
                json!({"id": x, "audit_head": {"seq": 9, "hash": "f".repeat(64)}}),
            );
        }
        let j = sync(&h, &mut known).await;
        assert_eq!(j.contradicted.len(), MAX_CONTRADICTED);
        // X really goes: a fresh deletion line, its log removed. Its pin is dropped with the deletion notice.
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&x)).unwrap();
        h.crew.push(
            "crewmate_deleted",
            json!({"id": x, "audit_head": xlog.head()}),
        );
        let j = sync(&h, &mut known).await;
        assert_eq!(j.notices.len(), 1);
        assert_eq!(known.contradicted.len(), MAX_CONTRADICTED, "still listed");
        // A new false line for Z has no room behind a full list: the crew proof stops before it, so a later removal of Y
        // is `more`, a wait with no name.
        h.crew.push(
            "crewmate_deleted",
            json!({"id": z, "audit_head": {"seq": 9, "hash": "f".repeat(64)}}),
        );
        // Accepting reaches the lines of the gone X.
        let n = accept_flow(&h.tool(), &mut known, &[], true).await.unwrap();
        assert_eq!(n, Some(MAX_CONTRADICTED));
        assert!(
            known.contradicted.is_empty(),
            "{}",
            known.contradicted.len()
        );
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&y)).unwrap();
        let j = sync(&h, &mut known).await;
        assert_eq!(ids(&j.contradicted), [z.as_str()], "Z's line is listed now");
        assert!(!j.contradicted_more);
        let target = format!("crewmate:{y}");
        assert!(
            j.alerts.iter().any(|a| a.0 == target && a.2 == "changed"),
            "{:?} {:?}",
            j.alerts,
            j.checked
                .iter()
                .map(|c| (&c.rec.log, c.status))
                .collect::<Vec<_>>()
        );
    }

    // More lines than the list keeps: the list is capped and the crew log is proven only up to the last line that fits, so
    // accepting the listed ones never clears lines nobody saw: the next verify lists the rest (and a line that arrives
    // meanwhile stays), until every one is accepted.
    #[tokio::test]
    async fn more_contradictions_than_the_cap_are_listed_in_turns_and_none_is_cleared_unseen() {
        let mut h = Hostd::new(1);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        let (id, _) = clone_parts(&h.mates[0]);
        let plant = |h: &mut Hostd| {
            h.crew.push(
                "crewmate_deleted",
                json!({"id": id, "audit_head": {"seq": 9, "hash": "f".repeat(64)}}),
            )
        };
        for _ in 0..MAX_CONTRADICTED + 3 {
            plant(&mut h);
        }
        let j = sync(&h, &mut known).await;
        assert_eq!(j.contradicted.len(), MAX_CONTRADICTED);
        assert!(j.contradicted_more);
        let later = sync(&h, &mut known).await;
        assert!(later.contradicted_more, "still said by the next sync");
        assert_eq!(known.contradicted.len(), MAX_CONTRADICTED);
        let listed = known.contradicted.clone();
        // One more arrives while the owner is looking.
        plant(&mut h);
        let n = accept_flow(&h.tool(), &mut known, &[], true).await.unwrap();
        assert_eq!(n, Some(MAX_CONTRADICTED));
        assert!(known.contradicted.is_empty());
        // The three that did not fit, and the one that came after, are listed now: none was cleared unseen.
        let next = sync(&h, &mut known).await;
        assert_eq!(next.contradicted.len(), 4, "{:?}", next.contradicted);
        assert!(!next.contradicted_more);
        assert!(next.contradicted.iter().all(|c| !listed.contains(c)));
        assert_eq!(
            accept_flow(&h.tool(), &mut known, &[], true).await.unwrap(),
            Some(4)
        );
        let after = sync(&h, &mut known).await;
        assert!(after.contradicted.is_empty() && !after.contradicted_more);
        assert_eq!(pin_exit(0, false, &after.checked), 0);
    }

    // #1054 security review N1: a deletion line the owner accepted as false is not a deletion: the crew pin can be that
    // very line, and the crewmate's log going away later must not make it the answer ("deleted", green) when nothing
    // else says so. It is a change, like any log that vanished.
    #[tokio::test]
    async fn an_accepted_false_deletion_line_never_answers_the_later_disappearance_of_that_log() {
        let mut h = Hostd::new(2);
        let mut known = ServerPins::default();
        let id = planted(&mut h, &mut known).await;
        let target = format!("crewmate:{id}");
        // A second sync, in which the planted line is the crew pin and the contradiction is listed.
        let first = sync(&h, &mut known).await;
        assert_eq!(ids(&first.contradicted), [id.as_str()]);
        assert_eq!(
            accept_flow(&h.tool(), &mut known, &[], true).await.unwrap(),
            Some(1)
        );
        let planted_seq = known.accepted_lines[0].seq;
        let crew_pin = known.pins.iter().find(|p| p.log == "crew").unwrap();
        assert_eq!(
            crew_pin.seq, planted_seq,
            "the crew pin is the accepted line"
        );
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&id)).unwrap();
        let j = sync(&h, &mut known).await;
        assert!(
            j.notices.is_empty(),
            "no green notice: {:?}",
            j.notices.len()
        );
        assert!(
            j.alerts.iter().any(|a| a.0 == target && a.2 == "changed"),
            "{:?}",
            j.alerts
        );
    }

    // The same, for a line that is still listed and has not been accepted: it is no answer either.
    #[tokio::test]
    async fn a_listed_false_deletion_line_never_answers_the_disappearance_of_that_log() {
        let mut h = Hostd::new(2);
        let mut known = ServerPins::default();
        let id = planted(&mut h, &mut known).await;
        let target = format!("crewmate:{id}");
        sync(&h, &mut known).await;
        std::fs::remove_dir_all(h.dir.path().join("crew").join(&id)).unwrap();
        let j = sync(&h, &mut known).await;
        assert!(j.notices.is_empty());
        assert!(j.alerts.iter().any(|a| a.0 == target && a.2 == "changed"));
    }

    // R6-1: a kept line does not match a reused id: it is dropped when that log shows a head again.
    #[tokio::test]
    async fn a_kept_deletion_line_is_dropped_when_its_id_is_seen_again_and_cannot_match_the_reused_id()
     {
        let mut h = Hostd::new(1);
        let mut known = ServerPins::default();
        sync(&h, &mut known).await;
        // A crewmate that never had a pin was deleted: the line is kept, nothing to match it yet.
        h.crew.push(
            "crewmate_deleted",
            json!({"id": "ghost", "audit_head": {"seq": 1, "hash": "a".repeat(64)}}),
        );
        sync(&h, &mut known).await;
        assert_eq!(known.deletions.len(), 1);
        // The id is reused: a new crewmate with that id. The old line goes.
        let mut ghost = h.enroll("ghost");
        let j = sync(&h, &mut known).await;
        assert!(known.deletions.is_empty(), "{:?}", known.deletions);
        assert!(
            j.contradicted.is_empty(),
            "the line was proven in an earlier sync"
        );
        assert!(known.pins.iter().any(|p| p.log == "crewmate:ghost"));
        // It goes away without a deletion line: the stale line must not answer for it.
        ghost.push("tool_call", json!({}));
        std::fs::remove_dir_all(h.dir.path().join("crew").join("ghost")).unwrap();
        let j = sync(&h, &mut known).await;
        assert!(
            j.alerts
                .iter()
                .any(|a| a.0 == "crewmate:ghost" && a.2 == "changed"),
            "{:?}",
            j.alerts
        );
    }

    #[test]
    fn pins_survive_a_round_trip_and_a_damaged_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pins.json");
        let mut f = PinFile::default();
        f.servers.insert(
            "me@srv".into(),
            ServerPins {
                key_id: "SHA256:x".into(),
                pins: vec![PinRec {
                    log: "crew".into(),
                    seq: 4,
                    hash: "a".repeat(64),
                    seen: 9,
                }],
                gone: vec!["crewmate:x".into()],
                contradicted: vec![Contradiction {
                    id: "y".into(),
                    seq: 3,
                    hash: "h".into(),
                }],
                deletions: vec!["{}".into()],
                behind: vec![BehindRec {
                    log: "crew".into(),
                    since: 1,
                    syncs: 2,
                    gap: 7,
                }],
                contradicted_more: true,
                accepted_lines: vec![Contradiction {
                    id: "z".into(),
                    seq: 5,
                    hash: "g".into(),
                }],
            },
        );
        save_pins(&p, &f).unwrap();
        assert_eq!(load_pins(&p).servers["me@srv"].pins[0].seq, 4);
        assert_eq!(load_pins(&p).servers["me@srv"].gone, ["crewmate:x"]);
        assert_eq!(load_pins(&p).servers["me@srv"].contradicted[0].seq, 3);
        assert!(load_pins(&p).servers["me@srv"].contradicted_more);
        assert_eq!(load_pins(&p).servers["me@srv"].accepted_lines[0].seq, 5);
        assert_eq!(load_pins(&p).servers["me@srv"].behind[0].gap, 7);
        assert_eq!(load_pins(&p).servers["me@srv"].deletions, ["{}"]);
        std::fs::write(&p, "{not json").unwrap();
        assert!(load_pins(&p).servers.is_empty());
    }
}
