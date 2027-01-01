//! One phone connection: pairing (unpaired phones), then scoped NDJSON dispatch.

use std::sync::Arc;

use iroh::endpoint::Connection;
use serde_json::{Value, json};
use tokio::io::BufReader;

use super::{Scope, line_scope, scope_here};
use crate::protocol::{self, HostCmd, Request};
use crate::pty::Out;
use crate::server::{Hub, LongLine, read_line};

/// Test hook: a pause right after the reply to a successful `pair`, which widens any window in which the phone
/// already reads "paired" while hostd does not count it as connected yet. Process-wide: under nextest every test is
/// its own process; under `cargo test` another test pairing meanwhile is only delayed, since the connection is live
/// before the reply either way.
#[cfg(test)]
pub(super) static TEST_PAUSE_AFTER_PAIR_REPLY: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// The requests a connection that is not paired may send before it is: a preview, then the redemption (or a pairing).
const MAX_UNPAIRED_REQUESTS: u32 = 4;

pub(super) async fn run(hub: Arc<Hub>, conn: Connection) {
    let node = conn.remote_id().to_string();
    let Ok((send, recv)) = conn.accept_bi().await else {
        return;
    };
    let mut lines = BufReader::new(recv);
    let (tx, rx) = crate::pty::out_channel();
    let writer = tokio::spawn(protocol::write_lines(rx, send));
    let m = hub.mobile.clone();

    if m.device(&node).is_none() {
        let (id, res, how) = join(&hub, &conn, &node, &mut lines, &tx).await;
        let res_ok = res.is_ok();
        if !res_ok {
            let _ = tx.force(protocol::reply_failure(id, res));
            drop(tx);
            if let Ok(mut send) = writer.await {
                let _ = send.finish();
            }
            // Let the reply reach the phone before the connection closes.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            conn.close(2u32.into(), b"not paired");
            return;
        }
        m.audit(&node, how, &json!({}));
        // Connected BEFORE the phone reads "paired": a permission prompt that arrives right after its pairing is
        // held for it, instead of answered `null` in the gap between the reply and `track`.
        m.track(&node, &conn);
        let _ = tx.force(protocol::reply_failure(id, res));
        #[cfg(test)]
        {
            let ms = TEST_PAUSE_AFTER_PAIR_REPLY.load(std::sync::atomic::Ordering::SeqCst);
            if ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            }
        }
    } else {
        m.track(&node, &conn);
    }
    // Another computer of this person is served as the local socket is, one connection per stream.
    if m.is_own(&node) {
        return super::own::run(&hub, &conn, &node, lines, tx, writer).await;
    }
    // Pushes (broadcasts, terminal output) pass this phone's scopes as they are now,
    // so a scope taken away on the desktop stops them at once; replies go straight out.
    let (push, mut pushes) = crate::pty::out_channel();
    let filter = {
        let (m, node, tx, hub) = (m.clone(), node.clone(), tx.clone(), hub.clone());
        tokio::spawn(async move {
            while let Some(line) = pushes.recv().await {
                let Some(dev) = m.device(&node) else { break };
                // The scopes the owner gave the device, within what its member may be pushed: what their role reaches (a
                // viewer's phone never hears a held call's input or a terminal, whatever its scopes say) and, for somebody
                // of some projects, those only.
                let allowed = line_scope(&line).is_some_and(|s| {
                    dev.scopes.contains(&s)
                        && crate::crew::members::push_allowed(&hub, &node, s, &line)
                });
                if !allowed {
                    continue;
                }
                // The phone's own queue is full: it is not reading. Stop draining `push`, so
                // that fills to its cap too and the pty drops this phone (`pty_dropped`; the
                // phone reattaches with replay) instead of hostd buffering for it.
                let line = if dev.scopes.contains(&Scope::Approve) {
                    line
                } else {
                    super::chats::hide_in_line(line)
                };
                while tx.send(line.clone()).is_err() {
                    if tx.is_closed() {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            }
        })
    };
    let conn_id = hub.add_subscriber(push.clone());
    hub.set_origin(conn_id, format!("phone:{node}"));
    let mut attached = Vec::new();
    let mut link = crate::lab::Link::default();
    while let Some(line) = read_line(&mut lines, LongLine::Close).await {
        let raw: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let id = raw["id"].as_u64().unwrap_or(0);
        // Re-checked per request: a revoke or scope change applies at once.
        let Some(dev) = m.device(&node) else { break };
        if at_once(&raw, &dev, id, &tx) {
            continue;
        }
        let req = match Request::from_value(&raw) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.force(protocol::reply(id, Err(format!("bad request: {e}"))));
                continue;
            }
        };
        let scope = match scope_here(&hub, &req.cmd) {
            Ok(s) => s,
            Err(e) => {
                // A call the member's role refuses says so, naming the role, whatever the device: "not available on
                // mobile" is only for what the role allows and a phone cannot make (and for the owner's phone, whose
                // role refuses nothing).
                let refusal = crate::crew::members::authorize(&hub, conn_id, &req.cmd)
                    .err()
                    .unwrap_or_else(|| match req.cmd {
                        HostCmd::Chat(_) => super::chats::refused(e),
                        _ => e.to_string().into(),
                    });
                let _ = tx.force(protocol::reply_failure(id, Err(refusal)));
                continue;
            }
        };
        if !dev.scopes.contains(&scope) {
            let _ = tx.force(protocol::reply_failure(
                id,
                Err(super::forbidden(scope).into()),
            ));
            continue;
        }
        if scope != Scope::Read && scope != Scope::TermRead {
            m.audit(&node, raw["cmd"].as_str().unwrap_or_default(), &raw["args"]);
        }
        // A part that is off refuses the phone as it refuses the desktop (`crate::care`).
        if let Some(failure) = crate::care::daemon::refused_command(&hub, &raw) {
            let _ = tx.force(protocol::reply_failure(id, Err(failure)));
            continue;
        }
        // The lab lane (`atlas hostd --lab`): terminals and agent actions belong to the main
        // hostd, reached through this phone's own link; what `Route::Local` leaves runs here.
        if let Some(lab) = &hub.lab {
            let args = &raw["args"];
            match &req.cmd {
                HostCmd::PtyAttach { .. } => {
                    let res = link.attach(lab, args.clone(), push.clone()).await;
                    let _ = tx.send(protocol::reply(id, res));
                    continue;
                }
                HostCmd::PtyDetach { .. } => {
                    let _ = tx.send(protocol::reply(id, link.detach(args.clone()).await));
                    continue;
                }
                cmd if !matches!(crate::lab::route(cmd), crate::lab::Route::Local) => {
                    let (lab, tx) = (lab.clone(), tx.clone());
                    let (name, args) = (
                        raw["cmd"].as_str().unwrap_or_default().to_string(),
                        args.clone(),
                    );
                    let cmd = req.cmd;
                    tokio::spawn(async move {
                        if let Some(res) =
                            crate::lab::dispatch(&lab, false, &cmd, &name, &args).await
                        {
                            let _ = tx.send(protocol::reply(id, res));
                        }
                    });
                    continue;
                }
                _ => {}
            }
        }
        let mut cmd = req.cmd;
        // The chats here are the owner's: a member of a crew server reaches none, whatever their role.
        if dev.member.is_some() {
            if matches!(cmd, HostCmd::Chat(_) | HostCmd::PaneFilePut { .. }) {
                let _ = tx.force(protocol::reply_failure(
                    id,
                    Err(super::chats::refused("member")),
                ));
                continue;
            }
            if let HostCmd::AgentsOverview { chats, .. } = &mut cmd {
                *chats = false;
            }
        }
        match cmd {
            // A phone is told its own scopes, so a view-only one shows no dead buttons.
            HostCmd::Info {} => {
                let mut info = hub.info();
                info["scopes"] = json!(dev.scopes);
                let _ = tx.force(protocol::reply(id, Ok(info)));
            }
            HostCmd::Chat(chat) if !dev.scopes.contains(&Scope::Approve) => {
                let (hub, tx) = (hub.clone(), tx.clone());
                tokio::spawn(async move {
                    let mut reply = crate::chat::handle_conn(&hub, chat, conn_id).await;
                    if let Ok(v) = &mut reply {
                        super::chats::hide_inputs(v);
                    }
                    let _ = tx.force(protocol::reply_failure(id, reply));
                });
            }
            // Answered here and not by `server::answer_for`, so its member is asked about here too.
            HostCmd::PtyAttach { .. }
                if let Err(f) = crate::crew::members::authorize(&hub, conn_id, &cmd) =>
            {
                let _ = tx.force(protocol::reply_failure(id, Err(f)));
            }
            HostCmd::PtyAttach {
                pty,
                replay,
                output,
            } => {
                let res = hub.get(&pty).map(|s| {
                    let info = s.attach(conn_id, push.clone(), replay, output);
                    attached.push(s);
                    info
                });
                let _ = tx.force(protocol::reply(id, res));
            }
            HostCmd::AgentSend { .. } if raw["args"]["command_id"].is_string() => {
                super::sends::spawn(&hub, &node, cmd, conn_id, id, &tx, line);
            }
            cmd => {
                tokio::spawn(crate::care::daemon::answer_guarded(
                    hub.clone(),
                    cmd,
                    conn_id,
                    id,
                    tx.clone(),
                    None,
                    line,
                ));
            }
        }
    }
    for s in attached {
        s.detach(conn_id);
    }
    hub.remove_subscriber(conn_id);
    m.untrack(&node, &conn);
    // Detached and unsubscribed: nothing more for this phone.
    filter.abort();
    drop(tx);
    let _ = writer.await;
    conn.close(0u32.into(), b"bye");
}

/// What a connection that is not paired asks until one request pairs it or ends it: `(id, reply, how)`. A device with no
/// pairing may preview an invite before it redeems it (the join sheet shows the server, the role and what it can do
/// first), so it gets a few requests; anything that does not pair it ends the connection.
async fn join(
    hub: &Arc<Hub>,
    conn: &Connection,
    node: &str,
    lines: &mut BufReader<iroh::endpoint::RecvStream>,
    tx: &Out,
) -> (u64, Result<Value, protocol::Failure>, &'static str) {
    let m = &hub.mobile;
    let mut asked = 0;
    loop {
        if asked >= MAX_UNPAIRED_REQUESTS {
            break (0, Err("not paired".into()), "pair");
        }
        let line = read_line(lines, LongLine::Close).await.unwrap_or_default();
        let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let id = v["id"].as_u64().unwrap_or(0);
        let a = &v["args"];
        asked += 1;
        let res: Result<Value, protocol::Failure> = match v["cmd"].as_str() {
            Some("pair") if a["kind"].as_str() == Some(super::OWN) => {
                super::own::pair(hub, conn, node, a).await
            }
            Some("pair") => m
                .pair(
                    node,
                    a["code"].as_str().unwrap_or_default(),
                    a["name"].as_str().unwrap_or("phone"),
                    a["kind"].as_str(),
                )
                .map(|d| json!({"device": d, "hostname": crate::server::hostname()}))
                .map_err(Into::into),
            Some("invite_preview") => {
                let r = crate::crew::members::invites::preview(
                    hub,
                    &m.invite_secret(node, a["invite"].as_str().unwrap_or_default()),
                );
                if r.is_ok() {
                    let _ = tx.force(protocol::reply_failure(id, r));
                    continue;
                }
                r
            }
            Some("invite_redeem") => crate::crew::members::invites::redeem(
                hub,
                node,
                crate::crew::members::invites::Join {
                    token: &m.invite_secret(node, a["invite"].as_str().unwrap_or_default()),
                    name: a["name"].as_str().unwrap_or_default(),
                    device: a["device"].as_str().unwrap_or_default(),
                    kind: a["kind"].as_str(),
                    github: a["github"].as_str(),
                },
            )
            .await
            .map(|mut d| {
                m.spend_invite_code(a["invite"].as_str().unwrap_or_default());
                d["hostname"] = json!(crate::server::hostname());
                d
            }),
            _ => Err("not paired".into()),
        };
        let how = if v["cmd"] == "invite_redeem" {
            "invite_redeem"
        } else {
            "pair"
        };
        break (id, res, how);
    }
}

/// Answers here, and says so, a `ping` (proof of life for a phone that heard nothing for a moment: nothing to read,
/// scope or audit) and a paired phone scanning a new code (it lost its local list): already trusted.
pub(crate) fn at_once(raw: &Value, dev: &super::Device, id: u64, tx: &crate::pty::Out) -> bool {
    let data = match raw["cmd"].as_str() {
        Some("ping") => json!({}),
        Some("pair") => json!({"device": dev, "hostname": crate::server::hostname()}),
        _ => return false,
    };
    let _ = tx.force(protocol::reply(id, Ok(data)));
    true
}
