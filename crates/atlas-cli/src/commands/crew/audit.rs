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

impl AtlasCommand for AuditArgs {
    async fn run(self) -> Result<()> {
        match self.command {
            AuditCommands::Verify(a) => a.run().await,
            AuditCommands::Export(a) => a.run().await,
            AuditCommands::Key(a) => a.run().await,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PinRec {
    log: String,
    seq: u64,
    hash: String,
    /// When this machine saw it (unix seconds).
    seen: u64,
}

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
            "pins": known.pins.iter().map(|p| Pin { log: p.log.clone(), seq: p.seq, hash: p.hash.clone() }).collect::<Vec<_>>(),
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
        let mut alerts = vec![];
        for p in answer["pins"].as_array().into_iter().flatten() {
            let rec = known.pins.iter().find(|k| {
                Some(k.log.as_str()) == p["log"].as_str() && Some(k.seq) == p["seq"].as_u64()
            });
            // Decided here, from the lines the server returned: its own verdict is only what it thinks.
            let status = rec.map_or("no_log", |r| local_pin_status(r, p, &answer["heads"]));
            if matches!(status, "changed" | "shorter" | "aged_out" | "too_long") {
                alerts.push((
                    p["log"].as_str().unwrap_or("").to_string(),
                    p["seq"].as_u64().unwrap_or(0),
                    status.to_string(),
                    rec.map_or(0, |r| r.seen),
                ));
                code = 1;
            }
        }
        let key_id = answer["key_id"].as_str().unwrap_or("").to_string();
        let key_changed = !known.key_id.is_empty() && known.key_id != key_id;
        let key_new = known.key_id.is_empty();
        if key_changed {
            code = code.max(4);
        }
        if self.json {
            println!(
                "{}",
                json!({"logs": answer["logs"], "pins": answer["pins"], "key_id": key_id, "key_changed": key_changed,
                       "isolated": answer["isolated"], "exit": code})
            );
        } else {
            for (log, name, r) in &human {
                print_report(log, name.as_deref(), r);
            }
            for (log, seq, status, seen) in &alerts {
                println!(
                    "\x1b[31m!\x1b[0m {}",
                    if status == "aged_out" || status == "too_long" {
                        t!(
                            "cmd_crew_audit_pin_unverified",
                            log = log.as_str(),
                            seq = *seq,
                            since = *seen
                        )
                    } else if status == "shorter" {
                        t!(
                            "cmd_crew_audit_pin_shorter",
                            log = log.as_str(),
                            seq = *seq,
                            since = *seen
                        )
                    } else {
                        t!(
                            "cmd_crew_audit_pin_changed",
                            log = log.as_str(),
                            seq = *seq,
                            since = *seen
                        )
                    }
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
        // Remember the heads (never over a change: a pin that failed stays, so the next run says so again).
        if !self.no_pin && alerts.is_empty() && !key_changed {
            known.key_id = key_id;
            for h in answer["heads"].as_array().into_iter().flatten() {
                let (Some(log), Some(seq), Some(hash)) =
                    (h["log"].as_str(), h["seq"].as_u64(), h["hash"].as_str())
                else {
                    continue;
                };
                known.pins.retain(|p| p.log != log);
                known.pins.push(PinRec {
                    log: log.into(),
                    seq,
                    hash: hash.into(),
                    seen: now(),
                });
            }
            save_pins(&path, &pins)?;
        }
        exit_for(code)
    }
}

/// What this machine decides about a pin from the lines the server returned (never from the server's own verdict):
/// `ok`, `changed`, `shorter` (the log ends before the pinned line), `aged_out` (the pinned line is older than anything
/// the server keeps: it may be retention or a log rewritten from just past it, so it is reported), `too_long` (more
/// lines than a proof carries) or `no_log`.
fn local_pin_status(rec: &PinRec, entry: &Value, heads: &Value) -> &'static str {
    let Some(h) = heads
        .as_array()
        .into_iter()
        .flatten()
        .find(|h| h["log"] == entry["log"])
    else {
        return "no_log";
    };
    let (Some(hs), Some(hh)) = (h["seq"].as_u64(), h["hash"].as_str()) else {
        return "no_log";
    };
    match entry["status"].as_str() {
        Some("no_log") => return "no_log",
        Some("aged_out") => return "aged_out",
        _ => {}
    }
    if hs < rec.seq {
        return "shorter";
    }
    let lines: Vec<String> = entry["proof"]["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str().map(str::to_string))
        .collect();
    let pin = Pin {
        log: rec.log.clone(),
        seq: rec.seq,
        hash: rec.hash.clone(),
    };
    let head = ac::Head {
        seq: hs,
        hash: hh.to_string(),
    };
    match ac::check_proof(&pin, &lines, entry["proof"]["truncated"] == true, &head) {
        ac::PinStatus::Ok => "ok",
        ac::PinStatus::TooLong => "too_long",
        _ => "changed",
    }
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

    // M2: the pin is judged by the lines, not by the server's word.
    #[test]
    fn a_pin_is_judged_from_the_proof_and_a_server_saying_ok_is_not_believed() {
        let proof: Value = serde_json::from_str(
            &std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../testdata/crew/crew_audit_proof.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let pin = &proof["pin"];
        let rec = PinRec {
            log: "crew".into(),
            seq: pin["seq"].as_u64().unwrap(),
            hash: pin["hash"].as_str().unwrap().into(),
            seen: 1,
        };
        let heads =
            json!([{"log": "crew", "seq": proof["head"]["seq"], "hash": proof["head"]["hash"]}]);
        let entry = json!({"log": "crew", "seq": rec.seq, "status": "ok",
                           "proof": {"lines": proof["lines"], "truncated": false}});
        assert_eq!(local_pin_status(&rec, &entry, &heads), "ok");
        // One line of the proof edited, the server still says ok: changed.
        let mut lines = proof["lines"].as_array().unwrap().clone();
        lines[1] = json!(lines[1].as_str().unwrap().replacen(
            "\"kind\":",
            "\"kind\":\"x\",\"k2\":",
            1
        ));
        let bad = json!({"log": "crew", "seq": rec.seq, "status": "ok", "proof": {"lines": lines, "truncated": false}});
        assert_eq!(local_pin_status(&rec, &bad, &heads), "changed");
        let long = json!({"log": "crew", "seq": rec.seq, "status": "ok", "proof": {"lines": [], "truncated": true}});
        assert_eq!(local_pin_status(&rec, &long, &heads), "too_long");
        let aged = json!({"log": "crew", "seq": rec.seq, "status": "aged_out", "proof": null});
        assert_eq!(local_pin_status(&rec, &aged, &heads), "aged_out");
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
            },
        );
        save_pins(&p, &f).unwrap();
        assert_eq!(load_pins(&p).servers["me@srv"].pins[0].seq, 4);
        std::fs::write(&p, "{not json").unwrap();
        assert!(load_pins(&p).servers.is_empty());
    }
}
