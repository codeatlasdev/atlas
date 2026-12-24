//! Judging one answer of the server's tool for one pin.

use super::*;

/// What the answer to a verification makes of this machine's pins.
pub(super) struct Judged {
    pub(super) checked: Vec<Checked>,
    /// `(log, pinned seq, status, seen)` of every pin that failed, and of a deleted crewmate's log that came back.
    pub(super) alerts: Vec<(String, u64, String, u64)>,
    pub(super) notices: Vec<Notice>,
    /// Logs proven only part of the way for too long (or whose gap does not shrink): a sync that cannot catch up.
    pub(super) behind: Vec<(String, u64)>,
    /// Deletion lines the crew log carries for crewmates whose log is still there: this sync's and the ones remembered
    /// until accepted.
    pub(super) contradicted: Vec<Contradiction>,
    /// More than [`MAX_CONTRADICTED`], or one that cannot be listed: said (exit 1) until the owner accepts.
    pub(super) contradicted_more: bool,
}

/// A pin dropped because the crew log says the crewmate was deleted.
pub(super) struct Notice {
    pub(super) log: String,
    /// The deletion names a later line of the log than the pinned one: lines never checked here went with it.
    pub(super) unproven: bool,
}

impl Notice {
    pub(super) fn sentence(&self) -> String {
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
pub(super) async fn judge_answer<F, Fut>(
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
