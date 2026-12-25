//! `atlas crew audit accept`: recording on this machine that a change was expected.

use super::*;

impl AcceptArgs {
    pub(super) async fn run(self) -> Result<()> {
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
pub(super) async fn accept_flow<F, Fut>(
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
    if !yes && !super::super::ask_yes_no(&t!("cmd_crew_audit_accept_prompt"), false)? {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
