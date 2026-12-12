//! The owner's commands over organization memory: `knowledge_list`, `knowledge_add`, `knowledge_update`,
//! `knowledge_decide` and `knowledge_policy_set` (cap `crew_knowledge`). Replies are the records as stored plus what a
//! client needs to show them; every change is audited in the crew-wide log (never with the text: a digest) and pushed as
//! `knowledge_changed`. A crewmate's own connection (`crewmate:<id>`) uses none of them: it could approve its own records.

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::conflict;
use super::record::{
    Confidence, Decided, Record, Source, SourceKind, Status, TextError, VERSION, clean, digest,
    same_fact_key,
};
use super::scope::{Scope, offered};
use super::{FORBIDDEN, FULL, MAX_LIVE, NOT_FOUND, shown_text};
use crate::crew::actor::Actor;
use crate::crew::{events, now_s};
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;

/// Records of a scope that crewmates read: active and not past their date.
fn active_live(records: &[Record], now: u64) -> usize {
    records
        .iter()
        .filter(|r| r.live(now) && r.status == Status::Active)
        .count()
}

/// A record as the owner reads it: its text with the writer's secrets replaced as of now (one set after the record was
/// written is covered), like every other reader's.
///
/// `conflicts` is the owner's review item: the records this one overlapped that crewmates still read, with their text
/// (`conflict`); absent once none is, so deciding either of the pair closes it.
fn view(hub: &Hub, r: &Record, now: u64) -> Value {
    let mut v = r.view(now);
    v["text"] = json!(shown_text(hub, r));
    let open = open_conflicts(hub, r, now);
    if open.is_empty() {
        v.as_object_mut().map(|o| o.remove("conflicts"));
    } else {
        v["conflicts"] = json!(
            open.iter()
                .map(|c| json!({"id": c.id, "text": shown_text(hub, c)}))
                .collect::<Vec<_>>()
        );
    }
    v
}

/// The records `r` overlapped that are still read, while `r` itself is not retracted.
fn open_conflicts(hub: &Hub, r: &Record, now: u64) -> Vec<Record> {
    let ids = r.conflicts();
    if ids.is_empty() || r.status == Status::Retracted {
        return vec![];
    }
    let Ok(scope) = Scope::parse(&r.scope) else {
        return vec![];
    };
    hub.crew
        .knowledge
        .read(&scope)
        .into_iter()
        .filter(|o| ids.contains(&o.id.as_str()) && o.readable(now))
        .collect()
}

/// Records one `knowledge_list` answers, at most.
const LIST_MAX: usize = 500;
const LIST_DEFAULT: usize = 100;

pub(crate) fn forbidden() -> Coded {
    Coded::new(
        FORBIDDEN,
        json!({}),
        "only the owner can use organization memory",
    )
}

pub(crate) fn not_found(id: &str) -> Coded {
    Coded::new(
        NOT_FOUND,
        json!({"id": id}),
        format!("knowledge record {id} not found"),
    )
}

pub(crate) fn full(scope: &str) -> Coded {
    Coded::new(
        FULL,
        json!({"scope": scope}),
        format!("the scope {scope} already holds {MAX_LIVE} records; retract or delete some first"),
    )
}

fn bad_text(e: TextError) -> Failure {
    invalid_argument("text", e.reason(), e.message()).into()
}

/// The owner's commands. `origin` is who is on the connection (`Hub::origin_of`).
pub(crate) fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.crew_host {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    if origin.starts_with("crewmate:") {
        return Err(forbidden().into());
    }
    let actor = Actor::from_origin(origin);
    match cmd {
        HostCmd::KnowledgeList {
            scope,
            status,
            limit,
        } => list(hub, scope, status, limit),
        HostCmd::KnowledgeAdd {
            scope,
            text,
            confidence,
            expires,
        } => add(hub, &scope, &text, confidence, expires, &actor),
        HostCmd::KnowledgeUpdate {
            id,
            text,
            confidence,
            expires,
        } => update(hub, &id, text, confidence, expires, &actor),
        HostCmd::KnowledgeDecide { id, action } => decide(hub, &id, &action, &actor),
        HostCmd::KnowledgePolicySet { write, ttl_days } => policy_set(hub, write, ttl_days, &actor),
        _ => Err("not a knowledge command".into()),
    }
}

fn policy_view(hub: &Hub) -> Value {
    let (policy, error) = hub.crew.knowledge.policy();
    let mut v = policy.effective();
    if let Some(e) = error {
        v["error"] = json!(e);
    }
    v
}

fn list(
    hub: &Hub,
    scope: Option<String>,
    status: Option<String>,
    limit: Option<usize>,
) -> Result<Value, Failure> {
    let now = now_s();
    let scope = scope
        .map(|s| Scope::parse(&s).map_err(|e| invalid_argument("scope", "invalid", e)))
        .transpose()?;
    let status = status
        .map(|s| {
            Status::parse(&s).ok_or_else(|| {
                invalid_argument(
                    "status",
                    "invalid",
                    "status is active, pending or retracted",
                )
            })
        })
        .transpose()?;
    let all = hub.crew.knowledge.all();
    let mut keys: Vec<String> = all.iter().map(|r| r.scope.clone()).collect();
    keys.sort();
    keys.dedup();
    let mut records: Vec<Record> = match &scope {
        Some(s) => all
            .into_iter()
            .filter(|r| r.scope == s.name_key())
            .collect(),
        None => all,
    };
    let count = |st: Status| records.iter().filter(|r| r.status == st).count();
    let counts = json!({
        "pending": count(Status::Pending), "active": count(Status::Active), "retracted": count(Status::Retracted),
    });
    records.retain(|r| status.is_none_or(|s| r.status == s));
    // What needs a decision first (a record waiting, then one that overlaps another), then what is read, then what is
    // hidden; the newest first within each.
    let flagged: std::collections::HashSet<String> = records
        .iter()
        .filter(|r| !open_conflicts(hub, r, now).is_empty())
        .map(|r| r.id.clone())
        .collect();
    records.sort_by(|a, b| {
        let rank = |r: &Record| match r.status {
            Status::Pending => 0,
            Status::Active if flagged.contains(&r.id) => 1,
            Status::Active => 2,
            Status::Retracted => 3,
        };
        (rank(a), std::cmp::Reverse(a.updated), &a.id).cmp(&(
            rank(b),
            std::cmp::Reverse(b.updated),
            &b.id,
        ))
    });
    records.truncate(limit.unwrap_or(LIST_DEFAULT).clamp(1, LIST_MAX));
    Ok(json!({
        "records": records.iter().map(|r| view(hub, r, now)).collect::<Vec<_>>(),
        "counts": counts,
        "policy": policy_view(hub),
        "scopes": offered(&hub.crew.store, &keys),
    }))
}

/// An expiry the owner sent: in the future, or `0` for none.
fn expiry(expires: Option<u64>, now: u64) -> Result<Option<Option<u64>>, Failure> {
    match expires {
        None => Ok(None),
        Some(0) => Ok(Some(None)),
        Some(e) if e > now => Ok(Some(Some(e))),
        Some(_) => Err(invalid_argument(
            "expires",
            "past",
            "expires is a time in the future (unix seconds), or 0 for none",
        )
        .into()),
    }
}

fn confidence_of(c: Option<String>) -> Result<Option<Confidence>, Failure> {
    c.map(|c| {
        Confidence::parse(&c).ok_or_else(|| {
            invalid_argument("confidence", "invalid", "confidence is low, medium or high").into()
        })
    })
    .transpose()
}

fn add(
    hub: &Hub,
    scope: &str,
    text: &str,
    confidence: Option<String>,
    expires: Option<u64>,
    actor: &Actor,
) -> Result<Value, Failure> {
    let now = now_s();
    let scope = Scope::parse(scope).map_err(|e| invalid_argument("scope", "invalid", e))?;
    if !scope.exists(&hub.crew.store) {
        return Err(invalid_argument(
            "scope",
            "not_found",
            format!("{} is not on this server", scope.name_key()),
        )
        .into());
    }
    let text = clean(&hub.crew.audit.scrubbed_owner(text)).map_err(bad_text)?;
    let confidence = confidence_of(confidence)?.unwrap_or(Confidence::Medium);
    let expires = expiry(expires, now)?.flatten();
    let key = scope.name_key();
    let (rec, fresh) = hub.crew.knowledge.write(|tx| {
        let here = tx.read(&scope);
        let same = same_fact_key(&text);
        if let Some(r) = here
            .iter()
            .find(|r| r.live(now) && same_fact_key(&r.text) == same)
        {
            return Ok::<_, Failure>((r.clone(), false));
        }
        // What crewmates read counts; a record waiting for a decision does not, so writers cannot crowd the owner out.
        if active_live(&here, now) >= MAX_LIVE {
            return Err(full(&key).into());
        }
        let mut rec = Record {
            v: VERSION,
            id: crate::paths::new_id(),
            rev: 1,
            scope: key.clone(),
            sha: digest(&text),
            text: text.clone(),
            source: Source::owner(actor.clone()),
            taint: None,
            confidence,
            ts: now,
            updated: now,
            expires,
            status: Status::Active,
            decided: None,
            extra: Default::default(),
        };
        rec.set_conflicts(&conflict::against(&here, &rec.id, None, &text, now));
        tx.append(&rec, now)
            .map_err(|e| Failure::from(format!("knowledge: {e}")))?;
        Ok((rec, true))
    })?;
    if fresh {
        hub.crew.audit.record(
            None,
            "knowledge_added",
            json!({
                "id": rec.id, "scope": key, "status": rec.status, "tainted": false,
                "bytes": rec.text.len(), "sha": rec.sha, "actor": actor.to_value(),
            }),
        );
        hub.broadcast(events::knowledge_changed(&key, &rec.id));
    }
    Ok(view(hub, &rec, now))
}

/// The record `id`, wherever it is.
fn find(hub: &Hub, id: &str) -> Result<(Record, Scope), Failure> {
    let rec = hub.crew.knowledge.find(id).ok_or_else(|| not_found(id))?;
    let scope = Scope::parse(&rec.scope).map_err(|e| Failure::from(format!("knowledge: {e}")))?;
    Ok((rec, scope))
}

fn changed(hub: &Hub, rec: &Record, action: &str, actor: &Actor) {
    hub.crew.audit.record(
        None,
        "knowledge_changed",
        json!({
            "id": rec.id, "scope": rec.scope, "action": action, "rev": rec.rev, "sha": rec.sha,
            "crewmate": rec.writer(), "actor": actor.to_value(),
        }),
    );
    hub.broadcast(events::knowledge_changed(&rec.scope, &rec.id));
}

fn update(
    hub: &Hub,
    id: &str,
    text: Option<String>,
    confidence: Option<String>,
    expires: Option<u64>,
    actor: &Actor,
) -> Result<Value, Failure> {
    let now = now_s();
    let text = text
        .map(|t| clean(&hub.crew.audit.scrubbed_owner(&t)).map_err(bad_text))
        .transpose()?;
    let confidence = confidence_of(confidence)?;
    let expires = expiry(expires, now)?;
    if text.is_none() && confidence.is_none() && expires.is_none() {
        return Err(invalid_argument(
            "id",
            "nothing_to_change",
            "send text, confidence or expires",
        )
        .into());
    }
    let (found, scope) = find(hub, id)?;
    let rec = hub.crew.knowledge.write(|tx| {
        // Read again under the lock: another change may have come between.
        let mut rec = tx
            .read(&scope)
            .into_iter()
            .find(|r| r.id == found.id)
            .ok_or_else(|| not_found(id))?;
        if let Some(t) = text.as_ref().filter(|t| **t != rec.text) {
            // The owner wrote this text now: it is theirs, and no stranger's text stands behind it.
            if rec.source.kind != SourceKind::Owner {
                let mut source = Source::owner(actor.clone());
                source.previous = Some(Box::new(rec.source.clone()));
                rec.source = source;
            }
            rec.taint = None;
            rec.sha = digest(t);
            rec.text = t.clone();
            // Another text, another pair: what it overlapped is looked at again.
            let skip = rec.supersedes().map(str::to_string);
            let others = tx.read(&scope);
            rec.set_conflicts(&conflict::against(
                &others,
                &rec.id,
                skip.as_deref(),
                t,
                now,
            ));
        }
        if let Some(c) = confidence {
            rec.confidence = c;
        }
        if let Some(e) = expires {
            rec.expires = e;
        }
        rec.rev += 1;
        rec.updated = now;
        tx.append(&rec, now)
            .map_err(|e| Failure::from(format!("knowledge: {e}")))?;
        Ok::<_, Failure>(rec)
    })?;
    changed(hub, &rec, "update", actor);
    Ok(view(hub, &rec, now))
}

fn decide(hub: &Hub, id: &str, action: &str, actor: &Actor) -> Result<Value, Failure> {
    let now = now_s();
    let (found, scope) = find(hub, id)?;
    enum Done {
        /// The record, and the one it replaced when the owner's approval was what retracted it.
        Version(Box<Record>, Option<Box<Record>>),
        Deleted(Box<Record>),
    }
    let done = hub.crew.knowledge.write(|tx| {
        let mut rec = tx
            .read(&scope)
            .into_iter()
            .find(|r| r.id == found.id)
            .ok_or_else(|| not_found(id))?;
        let not_now =
            |why: &str| -> Failure { invalid_argument("action", "not_applicable", why).into() };
        let (from, to) = (
            rec.status,
            match action {
                "approve" if rec.status == Status::Pending => Status::Active,
                "approve" => return Err(not_now("only a pending record can be approved")),
                "retract" if rec.status != Status::Retracted => Status::Retracted,
                "retract" => return Err(not_now("the record is retracted already")),
                "restore" if rec.status == Status::Retracted => rec
                    .decided
                    .as_ref()
                    .and_then(|d| d.from)
                    .filter(|f| *f != Status::Retracted)
                    // A retraction is not an approval: what was never approved comes back to be decided.
                    .unwrap_or(Status::Pending),
                "restore" => return Err(not_now("only a retracted record can be restored")),
                "delete" => {
                    tx.remove(&scope, &rec.id)
                        .map_err(|e| Failure::from(format!("knowledge: {e}")))?;
                    return Ok(Done::Deleted(Box::new(rec)));
                }
                _ => {
                    return Err(invalid_argument(
                        "action",
                        "invalid",
                        "action is approve, retract, restore or delete",
                    )
                    .into());
                }
            },
        );
        // What crewmates read is capped per scope: a decision that would go past it is the owner's to make room for.
        if to == Status::Active && active_live(&tx.read(&scope), now) >= MAX_LIVE {
            return Err(full(&rec.scope).into());
        }
        rec.status = to;
        rec.decided = Some(Decided {
            by: actor.clone(),
            ts: now,
            reason: None,
            from: Some(from),
        });
        rec.rev += 1;
        rec.updated = now;
        // It starts to be read now: the one it replaces stops, and what it overlaps is looked at against what is read.
        let mut retired = None;
        if to == Status::Active {
            let here = tx.read(&scope);
            let old = rec.supersedes().and_then(|id| {
                // Still the writer's own record: one the owner rewrote since is the owner's, and stays.
                here.iter().find(|r| {
                    r.id == id
                        && r.status != Status::Retracted
                        && r.source.kind == SourceKind::Agent
                        && r.writer() == rec.writer()
                })
            });
            rec.set_conflicts(&conflict::against(
                &here,
                &rec.id,
                rec.supersedes(),
                &rec.text,
                now,
            ));
            tx.append(&rec, now)
                .map_err(|e| Failure::from(format!("knowledge: {e}")))?;
            if action == "approve"
                && let Some(old) = old
            {
                let old = conflict::retire(tx, old.clone(), actor.clone(), &rec.id, now)
                    .map_err(|e| Failure::from(format!("knowledge: {e}")))?;
                retired = Some(Box::new(old));
            }
            return Ok(Done::Version(Box::new(rec), retired));
        }
        tx.append(&rec, now)
            .map_err(|e| Failure::from(format!("knowledge: {e}")))?;
        Ok(Done::Version(Box::new(rec), retired))
    })?;
    match done {
        Done::Version(rec, retired) => {
            changed(hub, &rec, action, actor);
            if let Some(old) = retired {
                changed(hub, &old, super::SUPERSEDED, actor);
            }
            Ok(view(hub, &rec, now))
        }
        Done::Deleted(rec) => {
            changed(hub, &rec, "delete", actor);
            Ok(json!({}))
        }
    }
}

fn policy_set(
    hub: &Hub,
    write: Option<Value>,
    ttl_days: Option<u64>,
    actor: &Actor,
) -> Result<Value, Failure> {
    let (before, _) = hub.crew.knowledge.policy();
    let change = json!({"write": write, "ttl_days": ttl_days});
    let after = before
        .changed(&change)
        .map_err(|(field, why)| Failure::from(invalid_argument(field, "invalid", why)))?;
    hub.crew
        .knowledge
        .save_policy(&after)
        .map_err(|e| Failure::from(format!("knowledge policy: {e}")))?;
    hub.crew.audit.record(
        None,
        "knowledge_policy_changed",
        json!({"before": before.effective(), "after": after.effective(), "actor": actor.to_value()}),
    );
    hub.broadcast(events::knowledge_changed("", ""));
    Ok(policy_view(hub))
}
