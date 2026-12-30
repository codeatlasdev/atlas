//! `atlas crew audit export` and `key`.

use super::*;

pub(super) fn print_export(r: &ExportReport) {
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
    pub(super) async fn run(self) -> Result<()> {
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
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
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
    pub(super) async fn run(self) -> Result<()> {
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
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
                    t!("cmd_crew_audit_key_changed", old = "", new = id)
                );
            }
        }
        Ok(())
    }
}
