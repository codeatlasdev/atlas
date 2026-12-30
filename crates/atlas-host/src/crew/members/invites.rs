//! Invites (#1313): how a person joins a crew server with one link, no SSH and no shell.
//!
//! The owner makes an invite for a role (`operator` or `viewer`), for a time (24 h by default, 7 days at most), for one
//! person (single use). hostd answers with a **token** that exists only in that reply: what it keeps is a salted hash.
//! The token is 16 characters (a 4-character tag that finds the invite, 12 that prove it; Crockford base32, so a person
//! can read it aloud), shown grouped (`ABCD-EFGH-JKMN-PQRS`) and carried by a link (`atlas://crew/join?...`, and the same
//! query behind the `#` of the site's join page, so the invite never reaches a web server).
//!
//! The invitee is a device with no pairing, so the two requests it may send are not [`HostCmd`]s: `invite_preview` (the
//! server, the owner, the role, what it can and cannot do, the crewmates) and `invite_redeem` (the device is paired as a
//! member's, with the role's ceiling as its scopes). They are answered by `mobile::session` before pairing, like `pair`.
//! The invite is never a pairing code: nothing here touches `Mobile::pair`'s code, and the 120-second code of
//! `mobile_pair_start` never grants a role.
//!
//! A token that is not right counts against the invite it names (five lock it, the pairing rule); one that names no
//! invite is answered like a wrong one, so a guess learns nothing. Past the token, a refusal says which: expired, used,
//! revoked or locked, with the owner's name so the sheet can say who to ask.
//!
//! Files: `<hostd dir>/members/invites.json` (0600), next to `members.json` and for the same reason (an older hostd never
//! looks there). Ended invites stay 30 days so the sheet can still say what happened to a link.

use std::path::{Path, PathBuf};

use atlas_core::progress::Coded;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::handlers::{github_of, name_of, projects_view, reach_given};
use super::{Member, OWNER, ProjectRole, Role, roles_view};
use crate::crew::actor::{Actor, Kind};
use crate::crew::now_s;
use crate::crew::store::GithubUser;
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;

pub const INVALID: &str = "crew.invite.invalid";
pub const EXPIRED: &str = "crew.invite.expired";
pub const USED: &str = "crew.invite.used";
pub const REVOKED: &str = "crew.invite.revoked";
pub const LOCKED: &str = "crew.invite.locked";
pub const NOT_FOUND: &str = "crew.invite.not_found";
pub const NOT_PENDING: &str = "crew.invite.not_pending";
pub const GITHUB: &str = "crew.invite.github";

/// The version of the link format a client of this build understands: a link with a higher `v` needs a newer Atlas.
pub const LINK_VERSION: u32 = 1;
/// The page that keeps an invite in its fragment and sends the person to Atlas, or to the download.
pub const JOIN_PAGE: &str = "https://atlas.codeatlas.com.br/join";

const DEFAULT_TTL: u64 = 24 * 3600;
const MAX_TTL: u64 = 7 * 24 * 3600;
const MIN_TTL: u64 = 60;
/// Wrong tokens that lock an invite.
const MAX_BAD: u32 = 5;
/// How long an ended invite is kept, so the join sheet can say what happened to it.
const KEEP_ENDED: u64 = 30 * 24 * 3600;
/// Pending invites at once: a list people can read, and a file that stays small.
const MAX_PENDING: usize = 50;
const MAX_NOTE: usize = 280;
/// The crewmates the join sheet shows.
const MAX_FACES: usize = 12;

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const TAG_LEN: usize = 4;
const TOKEN_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Pending,
    /// Five wrong tokens: nobody gets in with it any more; the owner makes another.
    Locked,
    Expired,
    Redeemed,
    Revoked,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Pending => "pending",
            State::Locked => "locked",
            State::Expired => "expired",
            State::Redeemed => "redeemed",
            State::Revoked => "revoked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum End {
    Redeemed,
    Revoked,
}

/// One invite as the file holds it: the hash of its token, never the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// `i-` and eight hex digits: what lists, revokes and the audit call it.
    id: String,
    /// The first characters of the token: how a token finds its invite.
    tag: String,
    salt: String,
    /// `sha256(salt || secret)`, hex.
    hash: String,
    role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    created_at: u64,
    expires_at: u64,
    /// The member who made it (`owner`).
    created_by: String,
    #[serde(default)]
    bad: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<(End, u64)>,
    /// The member made by redeeming it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member: Option<String>,
    /// The audit has said it expired.
    #[serde(default)]
    expired_said: bool,
    #[serde(default)]
    locked_said: bool,
    /// The projects the person will be here for; empty is the whole server. A hostd from before this drops the key, and
    /// would let the person in to all of it: see [`proof`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    projects: Vec<ProjectRole>,
}

/// What an invite keeps of its token. One to some projects is hashed in another way, so a hostd from before projects, which
/// reads the record as one to the whole server, finds the token wrong.
fn proof(salt: &str, secret: &str, whole_server: bool) -> String {
    if whole_server {
        hash(salt, secret)
    } else {
        hash(&format!("{salt}:projects"), secret)
    }
}

impl Record {
    fn state(&self, now: u64) -> State {
        match self.ended {
            Some((End::Redeemed, _)) => State::Redeemed,
            Some((End::Revoked, _)) => State::Revoked,
            None if now >= self.expires_at => State::Expired,
            None if self.bad >= MAX_BAD => State::Locked,
            None => State::Pending,
        }
    }

    /// When the record can go: well after it stopped being useful.
    fn gone_at(&self) -> u64 {
        self.ended
            .map_or(self.expires_at, |(_, at)| at.max(self.expires_at.min(at)))
            + KEEP_ENDED
    }

    /// The invite as a client lists it. Never a token or a hash.
    fn view(&self, hub: &Hub, now: u64) -> Value {
        let mut v = json!({
            "id": self.id,
            "role": self.role,
            "created_at": self.created_at,
            "expires_at": self.expires_at,
            "created_by": self.created_by,
            "state": self.state(now).name(),
        });
        if let Some(n) = &self.name {
            v["name"] = json!(n);
        }
        if let Some(n) = &self.note {
            v["note"] = json!(n);
        }
        if !self.projects.is_empty() {
            v["projects"] = projects_view(hub, &self.projects);
        }
        v
    }
}

#[derive(Default)]
struct Inner {
    records: Vec<Record>,
    fault: Option<String>,
}

/// The invites of one server, held in memory (this process is their only writer) and kept on disk.
pub(crate) struct Invites {
    path: PathBuf,
    inner: Mutex<Inner>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    invites: Vec<Record>,
}

impl Invites {
    pub(crate) fn new(hostd_dir: &Path) -> Self {
        let path = hostd_dir.join(super::DIR).join("invites.json");
        let mut inner = Inner::default();
        // tree-access: hostd's own invites file under its state dir, never a crewmate's tree
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<File>(&text) {
                Ok(f) => inner.records = f.invites,
                Err(e) => {
                    // i18n-ignore: log
                    eprintln!("atlas crew: {} is unreadable: {e}", path.display());
                    inner.fault = Some(e.to_string());
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: cannot read {}: {e}", path.display());
                inner.fault = Some(e.to_string());
            }
        }
        Self {
            path,
            inner: Mutex::new(inner),
        }
    }

    /// Change the records with `f` and keep the result on disk, or change nothing: the copy in memory moves only once the
    /// file holds the new list.
    fn edit<R>(
        &self,
        f: impl FnOnce(&mut Vec<Record>) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        let mut inner = self.inner.lock();
        if let Some(why) = &inner.fault {
            return Err(format!(
                "{} cannot be read ({why}): fix or remove it before changing the invites",
                self.path.display()
            )
            .into());
        }
        let mut next = inner.records.clone();
        let out = f(&mut next);
        // A failed change may still have counted a wrong token: keep that, it is what locks an invite.
        let keep = out.is_ok() || next != inner.records;
        if !keep {
            return out;
        }
        let now = now_s();
        next.retain(|r| r.gone_at() > now);
        let text = serde_json::to_string_pretty(&File {
            invites: next.clone(),
        })
        .map_err(|e| e.to_string())?;
        if let Some(dir) = self.path.parent() {
            // tree-access: hostd's own members directory under its state dir, never a crewmate's tree
            std::fs::create_dir_all(dir).map_err(|e| format!("invites: {e}"))?;
        }
        crate::paths::write_private(&self.path, text.as_bytes())
            .map_err(|e| format!("invites: {e}"))?;
        inner.records = next;
        out
    }

    fn records(&self) -> Vec<Record> {
        self.inner.lock().records.clone()
    }

    /// Test hook: the invite is past its expiry without anyone waiting for it (`mobile::invite_tests`, unix only).
    #[cfg(all(test, unix))]
    pub(crate) fn expire_now(&self, id: &str) {
        let _ = self.edit(|all| {
            if let Some(r) = all.iter_mut().find(|r| r.id == id) {
                r.expires_at = now_s().saturating_sub(1);
            }
            Ok(())
        });
    }

    /// Whether any invite can still be redeemed: what keeps the gateway's endpoint reachable for a server whose owner
    /// has not paired a device yet.
    pub(crate) fn any_pending(&self) -> bool {
        let now = now_s();
        self.inner
            .lock()
            .records
            .iter()
            .any(|r| r.state(now) == State::Pending)
    }
}

// ---- tokens ----------------------------------------------------------------------------------------------------

fn random_chars(n: usize) -> Result<String, Failure> {
    let mut b = vec![0u8; n];
    atlas_core::sys::random_bytes(&mut b).map_err(|e| format!("random: {e}"))?;
    // 256 is a multiple of 32: every character is equally likely.
    Ok(b.iter()
        .map(|b| ALPHABET[(*b & 31) as usize] as char)
        .collect())
}

fn hash(salt: &str, secret: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(b":");
    h.update(secret.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Equal without stopping at the first different byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// What a person typed or a link carried, as the 16 characters it is: case, dashes and spaces do not matter, and the
/// letters a person confuses with digits (`O`, `I`, `L`) are read as the digits.
pub(crate) fn normalize(token: &str) -> Option<String> {
    let t: String = token
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    (t.len() == TOKEN_LEN && t.bytes().all(|b| ALPHABET.contains(&b))).then_some(t)
}

/// `ABCD-EFGH-JKMN-PQRS`.
pub(crate) fn grouped(token: &str) -> String {
    token
        .as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}

// ---- links -----------------------------------------------------------------------------------------------------

/// The links that carry `token` to `reach` (`Mobile::reach`): `app` opens Atlas, `web` is the page that keeps the invite
/// in its fragment (what is shared, and what the QR code holds).
pub(crate) fn links(reach: &Value, token: &str) -> (String, String) {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("node", reach["node_id"].as_str().unwrap_or_default())
        .append_pair("name", reach["hostname"].as_str().unwrap_or_default());
    for a in reach["addrs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        q.append_pair("addr", a);
    }
    if let Some(r) = reach["relay_url"].as_str() {
        q.append_pair("relay", r);
    }
    q.append_pair("invite", token)
        .append_pair("v", &LINK_VERSION.to_string());
    let q = q.finish();
    (format!("atlas://crew/join?{q}"), format!("{JOIN_PAGE}#{q}"))
}

// ---- failures --------------------------------------------------------------------------------------------------

fn ended_args(hub: &Hub) -> Value {
    let owner = hub
        .crew
        .members
        .get(OWNER)
        .filter(|_| hub.crew.members.owner_named());
    let mut v = json!({"server": crate::server::hostname()});
    if let Some(o) = owner {
        v["owner"] = json!(o.name);
    }
    v
}

/// `crew.invite.invalid`: the token names no invite, or not with that secret.
pub(crate) fn invalid() -> Coded {
    Coded::new(
        INVALID,
        json!({}),
        "this invite is not valid: check the link or the code, or ask for a new invite",
    )
}

fn ended_failure(hub: &Hub, state: State) -> Coded {
    ended_coded(state, ended_args(hub))
}

/// The refusal of an invite that is over (`state`), with `args` (`server`, `owner?`).
pub(crate) fn ended_coded(state: State, args: Value) -> Coded {
    let (code, why) = match state {
        State::Expired => (EXPIRED, "has expired"),
        State::Redeemed => (USED, "was already used"),
        State::Revoked => (REVOKED, "was revoked"),
        State::Locked => (LOCKED, "is locked after five wrong tries"),
        State::Pending => return invalid(),
    };
    Coded::new(
        code,
        args,
        format!("this invite {why}: ask the owner for a new one"),
    )
}

/// `crew.invite.not_found`.
pub(crate) fn not_found(id: &str) -> Coded {
    Coded::new(
        NOT_FOUND,
        json!({"id": id}),
        format!("invite {id} not found"),
    )
}

/// `crew.invite.not_pending`: an invite that was used, revoked or has expired cannot be revoked or renewed.
pub(crate) fn not_pending(id: &str, state: State) -> Coded {
    Coded::new(
        NOT_PENDING,
        json!({"id": id, "state": state.name()}),
        format!("invite {id} is {}: make a new invite", state.name()),
    )
}

pub(crate) fn github_failure(login: &str, why: &str) -> Coded {
    Coded::new(
        GITHUB,
        json!({"login": login, "why": why}),
        match why {
            "unknown" => format!(
                "GitHub has no account named {login}: check the spelling, or leave it empty"
            ),
            _ => format!(
                "cannot reach GitHub to check {login}: try again, or leave the account empty and add it later"
            ),
        },
    )
}

// ---- audit -----------------------------------------------------------------------------------------------------

fn audit(hub: &Hub, kind: &str, fields: Value) {
    hub.crew.audit.record(None, kind, fields);
}

fn owner_actor(hub: &Hub, origin: &str) -> Value {
    Actor::of(hub, origin).to_value()
}

/// Say, once, what has become of invites that ran out or were locked while nobody was asking. Called by every request
/// that reads the invites and by the sweep [`start`] runs.
pub(crate) fn sweep(hub: &Hub) {
    let now = now_s();
    let invites = &hub.crew.members.invites;
    let due = invites.records().iter().any(|r| {
        (r.state(now) == State::Expired && !r.expired_said)
            || (r.state(now) == State::Locked && !r.locked_said)
    });
    if !due {
        return;
    }
    let mut lines = vec![];
    let _ = invites.edit(|all| {
        for r in all.iter_mut() {
            match r.state(now) {
                State::Expired if !r.expired_said => {
                    r.expired_said = true;
                    lines.push(("invite_expired", json!({"id": r.id, "role": r.role})));
                }
                State::Locked if !r.locked_said => {
                    r.locked_said = true;
                    lines.push(("invite_locked", json!({"id": r.id, "role": r.role})));
                }
                _ => {}
            }
        }
        Ok(())
    });
    for (kind, fields) in lines {
        audit(hub, kind, fields);
    }
}

/// Run [`sweep`] every minute until hostd stops.
pub(crate) fn start(hub: std::sync::Weak<Hub>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(h) = hub.upgrade() else { return };
            sweep(&h);
        }
    });
}

// ---- the owner's commands --------------------------------------------------------------------------------------

pub(crate) async fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    sweep(hub);
    match cmd {
        HostCmd::InviteCreate {
            role,
            name,
            note,
            expires_in_s,
            projects,
        } => {
            let reach = reach_given(hub, role.as_deref(), &projects)?;
            create(hub, reach, name, note, expires_in_s, origin).await
        }
        HostCmd::InviteList {} => Ok(list(hub)),
        HostCmd::InviteRenew { id } => renew(hub, &id, origin).await,
        HostCmd::InviteRevoke { id } => revoke(hub, &id, origin),
        _ => Err("not an invite command".into()),
    }
}

fn list(hub: &Hub) -> Value {
    let now = now_s();
    let mut pending: Vec<Record> = hub
        .crew
        .members
        .invites
        .records()
        .into_iter()
        .filter(|r| matches!(r.state(now), State::Pending | State::Locked))
        .collect();
    pending.sort_by_key(|r| std::cmp::Reverse(r.created_at));
    json!({"invites": pending.iter().map(|r| r.view(hub, now)).collect::<Vec<_>>()})
}

/// The token's secret half, hashed with a fresh salt.
struct Secret {
    token: String,
    tag: String,
    salt: String,
    hash: String,
}

fn secret(taken: &[Record], whole_server: bool) -> Result<Secret, Failure> {
    loop {
        let token = random_chars(TOKEN_LEN)?;
        let tag = token[..TAG_LEN].to_string();
        if taken.iter().any(|r| r.tag == tag) {
            continue;
        }
        let salt = atlas_core::sys::random_hex(8).map_err(|e| e.to_string())?;
        let hash = proof(&salt, &token[TAG_LEN..], whole_server);
        return Ok(Secret {
            token,
            tag,
            salt,
            hash,
        });
    }
}

/// The row of the role table (`member_list.roles`) for `role`: `{role, can, cannot}`, ability ids hostd enforces.
fn table_of(role: Role) -> Value {
    roles_view()
        .as_array()
        .and_then(|a| a.iter().find(|x| x["role"] == role.name()))
        .cloned()
        .unwrap_or(Value::Null)
}

async fn reply_with(hub: &Hub, rec: &Record, token: &str) -> Result<Value, Failure> {
    hub.mobile.ensure_endpoint().await?;
    let reach = hub.mobile.reach();
    let (app, web) = links(&reach, token);
    let table = table_of(rec.role);
    let mut reply = json!({
        "invite": rec.view(hub, now_s()),
        "token": token,
        "code": grouped(token),
        "link": web,
        "app_link": app,
        "node": reach["node_id"],
        "can": table["can"],
        "cannot": table["cannot"],
        "owner": owner_view(hub),
    });
    hub.mobile.add_invite_code(&mut reply, &rec.id, token).await;
    Ok(reply)
}

/// `{name, named}`: the owner's name, and whether they gave one (`named: false`: "Owner" is not a name).
fn owner_view(hub: &Hub) -> Value {
    json!({"name": hub.crew.members.get(OWNER).map(|o| o.name), "named": hub.crew.members.owner_named()})
}

async fn create(
    hub: &Hub,
    (role, projects): (Role, Vec<ProjectRole>),
    name: Option<String>,
    note: Option<String>,
    expires_in_s: Option<u64>,
    origin: &str,
) -> Result<Value, Failure> {
    let name = name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .map(|n| name_of(&n))
        .transpose()?;
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if let Some(n) = &note
        && (n.chars().count() > MAX_NOTE || n.chars().any(|c| c.is_control() && c != '\n'))
    {
        return Err(invalid_argument(
            "note",
            "invalid",
            format!("a note is at most {MAX_NOTE} characters"),
        )
        .into());
    }
    let ttl = expires_in_s.unwrap_or(DEFAULT_TTL);
    if !(MIN_TTL..=MAX_TTL).contains(&ttl) {
        return Err(invalid_argument(
            "expires_in_s",
            "invalid",
            "an invite lasts from a minute to 7 days (604800 seconds)",
        )
        .into());
    }
    let created_by = Actor::of(hub, origin).id;
    let now = now_s();
    let id = format!(
        "i-{}",
        atlas_core::sys::random_hex(4).map_err(|e| e.to_string())?
    );
    let (rec, token) = hub.crew.members.invites.edit(|all| {
        if all
            .iter()
            .filter(|r| r.state(now) == State::Pending)
            .count()
            >= MAX_PENDING
        {
            return Err(invalid_argument(
                "invites",
                "full",
                format!("{MAX_PENDING} invites are waiting: revoke some first"),
            )
            .into());
        }
        let s = secret(all, projects.is_empty())?;
        let rec = Record {
            id,
            tag: s.tag,
            salt: s.salt,
            hash: s.hash,
            role,
            name,
            note,
            created_at: now,
            expires_at: now + ttl,
            created_by,
            bad: 0,
            ended: None,
            member: None,
            expired_said: false,
            locked_said: false,
            projects,
        };
        all.push(rec.clone());
        Ok((rec, s.token))
    })?;
    let mut fields = json!({"id": rec.id, "role": rec.role, "name": rec.name, "expires_at": rec.expires_at,
                            "actor": owner_actor(hub, origin)});
    if !rec.projects.is_empty() {
        fields["projects"] = json!(rec.projects);
    }
    audit(hub, "invite_created", fields);
    reply_with(hub, &rec, &token).await
}

/// A new token for a pending invite: the same id, role and expiry, and the link that was shown stops working. hostd keeps
/// no token, so "Copy link" of a list is this.
async fn renew(hub: &Hub, id: &str, origin: &str) -> Result<Value, Failure> {
    let now = now_s();
    let (rec, token) = hub.crew.members.invites.edit(|all| {
        let at = all
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| Failure::from(not_found(id)))?;
        let state = all[at].state(now);
        if state != State::Pending {
            return Err(not_pending(id, state).into());
        }
        let others: Vec<Record> = all.iter().filter(|r| r.id != id).cloned().collect();
        let s = secret(&others, all[at].projects.is_empty())?;
        let r = &mut all[at];
        r.tag = s.tag;
        r.salt = s.salt;
        r.hash = s.hash;
        r.bad = 0;
        Ok((r.clone(), s.token))
    })?;
    audit(
        hub,
        "invite_renewed",
        json!({"id": rec.id, "actor": owner_actor(hub, origin)}),
    );
    reply_with(hub, &rec, &token).await
}

fn revoke(hub: &Hub, id: &str, origin: &str) -> Result<Value, Failure> {
    let now = now_s();
    hub.crew.members.invites.edit(|all| {
        let r = all
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| Failure::from(not_found(id)))?;
        let state = r.state(now);
        // A locked invite is still the owner's to take back; an ended one is not.
        if !matches!(state, State::Pending | State::Locked) {
            return Err(not_pending(id, state).into());
        }
        r.ended = Some((End::Revoked, now));
        Ok(())
    })?;
    audit(
        hub,
        "invite_revoked",
        json!({"id": id, "actor": owner_actor(hub, origin)}),
    );
    Ok(json!({"revoked": id}))
}

// ---- the invitee's requests ------------------------------------------------------------------------------------

/// Find the invite `token` names and check its secret, counting a wrong one against the invite. The record, whatever
/// its state: what the state means is the caller's.
fn verify(hub: &Hub, token: &str) -> Result<Record, Failure> {
    let token = normalize(token).ok_or_else(|| Failure::from(invalid()))?;
    let (tag, secret) = token.split_at(TAG_LEN);
    let now = now_s();
    let mut locked_now = None;
    let out = hub.crew.members.invites.edit(|all| {
        let r = all
            .iter_mut()
            .find(|r| r.tag == tag)
            .ok_or_else(|| Failure::from(invalid()))?;
        // An invite that is over is not counted against: a wrong token on it is answered as any wrong token.
        let live = r.state(now) == State::Pending;
        if same(&r.hash, &proof(&r.salt, secret, r.projects.is_empty())) {
            return Ok(r.clone());
        }
        if live {
            r.bad += 1;
            if r.bad >= MAX_BAD {
                r.locked_said = true;
                locked_now = Some((r.id.clone(), r.role));
            }
        }
        Err(invalid().into())
    });
    if let Some((id, role)) = locked_now {
        audit(hub, "invite_locked", json!({"id": id, "role": role}));
    }
    out
}

fn pending_of(hub: &Hub, token: &str) -> Result<Record, Failure> {
    sweep(hub);
    let r = verify(hub, token)?;
    match r.state(now_s()) {
        State::Pending => Ok(r),
        s => Err(ended_failure(hub, s).into()),
    }
}

/// What the join sheet shows before anyone joins. A wrong token is counted; a right one changes nothing.
pub(crate) fn preview(hub: &Hub, token: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    let r = pending_of(hub, token)?;
    let table = table_of(r.role);
    // The faces of what they are invited to: an invite to a project says nothing of the others.
    let theirs = |id: &str| {
        r.projects.is_empty()
            || hub
                .crew
                .store
                .group_of(id)
                .is_some_and(|g| r.projects.iter().any(|p| p.group == g))
    };
    let crewmates: Vec<Value> = hub
        .crew
        .store
        .list_crewmates()
        .into_iter()
        .filter(|c| theirs(&c.id))
        .take(MAX_FACES)
        .map(|c| {
            json!({"id": c.id, "name": c.name,
                   "role": c.role.chars().take(160).collect::<String>(), "look": c.look})
        })
        .collect();
    let by = hub.crew.members.get(&r.created_by);
    let mut v = json!({
        "id": r.id,
        "role": r.role,
        "name": r.name,
        "note": r.note,
        "expires_at": r.expires_at,
        "server": {"name": crate::server::hostname(), "node_id": hub.mobile.node_id()},
        "owner": owner_view(hub),
        "invited_by": by.map(|m| json!({"id": m.id, "name": m.name})),
        "can": table["can"],
        "cannot": table["cannot"],
        "crewmates": crewmates,
        "link_version": LINK_VERSION,
    });
    if !r.projects.is_empty() {
        v["projects"] = projects_view(hub, &r.projects);
    }
    Ok(v)
}

/// The id GitHub gives `login`, for the noreply address that credits them on a pull request.
async fn resolve_github(login: &str) -> Result<GithubUser, Failure> {
    // The shape of a login is checked before anything is asked of GitHub.
    github_of(&GithubUser {
        login: login.to_string(),
        id: 1,
    })?;
    let http = crate::crew::github::app::http::Http::default();
    let got = http
        .json(
            reqwest::Method::GET,
            &format!("users/{login}"),
            crate::crew::github::app::http::Auth::None,
            None,
        )
        .await;
    match got {
        Ok(v) => match (v["login"].as_str(), v["id"].as_u64()) {
            (Some(l), Some(id)) if id > 0 => Ok(GithubUser {
                login: l.to_string(),
                id,
            }),
            _ => Err(github_failure(login, "unknown").into()),
        },
        Err(e) if e.status == 404 => Err(github_failure(login, "unknown").into()),
        Err(_) => Err(github_failure(login, "unreachable").into()),
    }
}

/// What the invitee sends with `invite_redeem`.
pub(crate) struct Join<'a> {
    pub token: &'a str,
    /// The display name the person chose (the invite's own name when left empty).
    pub name: &'a str,
    /// The name of this device in the owner's list.
    pub device: &'a str,
    pub kind: Option<&'a str>,
    /// A GitHub login, optional.
    pub github: Option<&'a str>,
}

/// Redeem the invite: a member with the invited role, and the device `node` paired as theirs with that role's ceiling as
/// its scopes. Single use: the invite is spent before anything else is written, and given back if the rest fails.
pub(crate) async fn redeem(hub: &Hub, node: &str, j: Join<'_>) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    let rec = pending_of(hub, j.token)?;
    let name = if j.name.trim().is_empty() {
        rec.name.clone().unwrap_or_default()
    } else {
        j.name.to_string()
    };
    let name = name_of(&name)?;
    let github = match j.github.map(str::trim).filter(|g| !g.is_empty()) {
        Some(login) => Some(resolve_github(login).await?),
        None => None,
    };
    // A project deleted since the invite was made is not joined; with none left there is nothing to join, and an empty
    // list would be the whole server.
    let mut projects = rec.projects.clone();
    projects.retain(|p| hub.crew.store.load_group(&p.group).is_ok());
    if projects.is_empty() && !rec.projects.is_empty() {
        return Err(ended_failure(hub, State::Revoked).into());
    }
    let now = now_s();
    // Spent first: two redemptions at once cannot both pass this.
    hub.crew.members.invites.edit(|all| {
        let r = all
            .iter_mut()
            .find(|r| r.id == rec.id)
            .ok_or_else(|| Failure::from(invalid()))?;
        match r.state(now) {
            State::Pending => {}
            s => return Err(ended_failure(hub, s).into()),
        }
        r.ended = Some((End::Redeemed, now));
        Ok(())
    })?;
    let id = format!(
        "m-{}",
        atlas_core::sys::random_hex(4).map_err(|e| e.to_string())?
    );
    let member = Member {
        id: id.clone(),
        name,
        role: rec.role,
        github,
        created_at: now,
        invited_by: Some(rec.created_by.clone()),
        notify: None,
        follows: Vec::new(),
        projects,
    };
    let device = j.device.trim();
    let made = hub.crew.members.add(member.clone()).and_then(|()| {
        hub.mobile
            .enroll(
                node,
                if device.is_empty() { "Device" } else { device },
                j.kind,
                Some(id.clone()),
                member.role.ceiling().to_vec(),
            )
            .map_err(Failure::from)
    });
    let dev = match made {
        Ok(d) => d,
        Err(e) => {
            // Nothing was granted: the member goes, and the invite is as it was.
            let _ = hub.crew.members.undo_add(&id);
            let _ = hub.crew.members.invites.edit(|all| {
                if let Some(r) = all.iter_mut().find(|r| r.id == rec.id) {
                    r.ended = None;
                }
                Ok(())
            });
            return Err(e);
        }
    };
    let _ = hub.crew.members.invites.edit(|all| {
        if let Some(r) = all.iter_mut().find(|r| r.id == rec.id) {
            r.member = Some(id.clone());
        }
        Ok(())
    });
    let actor = Actor {
        kind: Kind::Person,
        id: id.clone(),
        device: Some(format!("phone:{node}")),
        name: None,
        via: None,
    }
    .to_value();
    audit(
        hub,
        "invite_redeemed",
        json!({"id": rec.id, "member": id, "role": member.role, "actor": actor}),
    );
    audit(
        hub,
        "member_joined",
        json!({"member": id, "name": member.name, "role": member.role, "invited_by": rec.created_by,
               "device": format!("phone:{node}"), "invite": rec.id}),
    );
    crate::crew::notify::member_joined(hub, &member);
    hub.broadcast(crate::crew::events::member_joined(&member));
    let table = table_of(member.role);
    let mut v = json!({
        "device": dev,
        "member": {"id": member.id, "name": member.name, "role": member.role, "github": member.github},
        "note": rec.note,
        "owner": owner_view(hub),
        "can": table["can"],
        "cannot": table["cannot"],
    });
    if !member.projects.is_empty() {
        v["member"]["projects"] = projects_view(hub, &member.projects);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_read_the_way_a_person_says_it() {
        assert_eq!(
            normalize("abcd-efgh-jkmn-pqrs").as_deref(),
            Some("ABCDEFGHJKMNPQRS")
        );
        // Letters people mix up with digits.
        assert_eq!(
            normalize("0000 1111 0000 1111").as_deref(),
            normalize("OOOO IIII oooo llll").as_deref()
        );
        assert_eq!(normalize("ABCD-EFGH-JKMN"), None, "too short");
        assert_eq!(
            normalize("ABCD-EFGH-JKMN-PQRU"),
            None,
            "U is not in the alphabet"
        );
        assert_eq!(grouped("ABCDEFGHJKMNPQRS"), "ABCD-EFGH-JKMN-PQRS");
    }

    #[test]
    fn what_the_file_keeps_is_not_the_token() {
        let s = secret(&[], true).unwrap();
        assert_eq!(s.token.len(), TOKEN_LEN);
        assert_ne!(s.hash, s.token[TAG_LEN..]);
        assert!(same(&s.hash, &hash(&s.salt, &s.token[TAG_LEN..])));
        assert!(!same(&s.hash, &hash(&s.salt, "AAAAAAAAAAAA")));
    }

    // A hostd from before projects reads such an invite as one to the whole server: what it computes for the right token must
    // not be what is stored.
    #[test]
    fn an_older_hostd_finds_the_token_of_an_invite_to_a_project_wrong() {
        let s = secret(&[], false).unwrap();
        let older = hash(&s.salt, &s.token[TAG_LEN..]);
        assert!(!same(&s.hash, &older));
        assert!(same(&s.hash, &proof(&s.salt, &s.token[TAG_LEN..], false)));
    }

    #[test]
    fn the_links_carry_the_invite_and_the_web_one_keeps_it_in_the_fragment() {
        let reach = json!({"node_id": "ab", "addrs": ["10.0.0.2:5000"], "relay_url": "https://r.example/", "hostname": "box one"});
        let (app, web) = links(&reach, "ABCDEFGHJKMNPQRS");
        assert!(
            app.starts_with("atlas://crew/join?node=ab&name=box+one&addr=10.0.0.2%3A5000"),
            "{app}"
        );
        assert!(app.ends_with("&invite=ABCDEFGHJKMNPQRS&v=1"), "{app}");
        let (page, fragment) = web.split_once('#').unwrap();
        assert_eq!(page, JOIN_PAGE);
        assert!(fragment.contains("invite=ABCDEFGHJKMNPQRS"), "{web}");
        assert!(
            !page.contains("ABCDEFGH"),
            "the token must stay behind the #: {web}"
        );
    }
}
