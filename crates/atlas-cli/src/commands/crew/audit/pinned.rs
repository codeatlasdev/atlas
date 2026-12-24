//! Holding a server's logs against this machine's pins.

use super::*;

/// How far a pin got.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decided {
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
pub(super) async fn decide_pin<F, Fut>(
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
pub(super) struct Checked {
    pub(super) rec: PinRec,
    /// `ok`, `changed`, `shorter`, `aged_out`, `too_long`, `no_log` (a crewmate the crew log says was deleted) or
    /// `more` (proven part of the way: see `progress`).
    pub(super) status: &'static str,
    /// The head the server reported for the log.
    pub(super) head: Option<ac::Head>,
    /// For `more`: the line this machine proved up to, the pin from now on (none: the pin stays, a decision waits).
    pub(super) progress: Option<Pin>,
    /// For `no_log`: lines of the crewmate's log that this machine never checked went with the deletion.
    pub(super) unproven: bool,
    /// For `more`: how many lines are left between the line proven up to and the head.
    pub(super) gap: u64,
}

pub(super) fn head_of(reply: &Value, log: &str) -> Option<ac::Head> {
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
pub(super) async fn check_pins<F, Fut>(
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
pub(super) struct Deletions {
    /// The lines to keep for the sync that finds a log gone.
    pub(super) keep: Vec<String>,
    /// Deletion lines of the crew log for crewmates whose log is still there.
    pub(super) contradicted: Vec<Contradiction>,
    /// One that cannot be listed (not an id hostd writes) was found: it is said until the owner accepts everything.
    pub(super) unlisted: bool,
    /// More than the list has room for: the crew log is proven only up to the first that did not fit.
    pub(super) cut: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
