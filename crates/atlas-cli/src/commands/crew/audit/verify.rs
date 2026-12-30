//! `atlas crew audit verify`: of a server, or of an export file offline.

use super::*;

impl VerifyArgs {
    pub(super) async fn run(self) -> Result<()> {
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
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
                    pin_sentence(status, log, *seq, *seen)
                );
            }
            for n in &notices {
                println!("  {}", n.sentence());
            }
            for c in &contradicted {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
                    t!("cmd_crew_audit_deleted_alive", id = c.id.as_str())
                );
            }
            if contradicted_more {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
                    t!("cmd_crew_audit_contradicted_more")
                );
            }
            for (log, gap) in &behind {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Needs),
                    t!("cmd_crew_audit_behind", log = log.as_str(), gap = *gap)
                );
            }
            if key_changed {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
