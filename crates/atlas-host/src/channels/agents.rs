//! What an agent does in a channel, as itself: it sees the channels it is a member of and no other, posts as a member,
//! makes channels with those it may write to and leaves them. Renaming, removing others, stopping and deleting stay the
//! person's.

use super::*;
use crate::mail::{Agent, Row};

/// The most channels one agent may have made that are still there.
const MADE_MAX: usize = 5;

/// An agent that runs a command, proved by hostd.
pub(crate) enum By {
    /// In a terminal or a chat of this computer.
    Agent(Agent),
    /// A crewmate, through the tools of its own task; `open`: that task may reach the person's agents.
    Crewmate { id: String, open: bool },
}

/// The one that calls, as the directory knows it.
struct Me {
    row: Row,
    /// What it is as a member of a channel.
    item: String,
    open: bool,
}

impl Me {
    fn of(hub: &Hub, by: By) -> Result<Self, Failure> {
        let (row, open) = match by {
            By::Agent(a) => (crate::mail::calling_row(hub, &a), true),
            By::Crewmate { id, open } => (crate::mail::crewmate_row(hub, &id), open),
        };
        let row = row.ok_or_else(|| {
            fail(
                FORBIDDEN,
                json!({}),
                "Atlas cannot tell which agent this is",
            )
        })?;
        let item = item(&row);
        Ok(Self { row, item, open })
    }

    /// The channel `id`, only for a member of it: nothing says that another exists. A crewmate reads the words of the
    /// person's agents in it only where it may see them.
    fn channel(&self, hub: &Hub, id: &str) -> Result<(Channel, Member), Failure> {
        let c = load(hub, id)?;
        let me = self.member(&c).ok_or_else(|| not_found(id))?.clone();
        if self.row.crewmate.is_some() {
            for other in c.members.iter().filter(|m| !m.key.starts_with("crewmate:")) {
                crate::mail::may_meet(hub, &self.row.key, &other.key, self.open)?;
            }
        }
        Ok((c, me))
    }

    fn member<'a>(&self, c: &'a Channel) -> Option<&'a Member> {
        c.members.iter().find(|m| m.key == self.row.key)
    }

    /// The item of `who`, a name or an item, refused where this one may not write to it.
    fn may_add(&self, hub: &Hub, who: &str) -> Result<String, Failure> {
        let item = item_of(hub, who)?;
        let key = key_of(&item);
        if key != self.row.key {
            crate::mail::may_name(hub, &self.row.key, &key, self.open)?;
        }
        Ok(item)
    }
}

/// The item a member of the directory is in a channel.
fn item(row: &Row) -> String {
    match &row.crewmate {
        Some(id) => format!("crewmate:local/{id}"),
        None => row.key.clone(),
    }
}

/// The mail's key of an item.
fn key_of(item: &str) -> String {
    match item
        .strip_prefix("crewmate:")
        .and_then(|r| r.rsplit_once('/'))
    {
        Some((_, id)) => format!("crewmate:{id}"),
        None => item.to_string(),
    }
}

/// `who` as an item: as it is when it is one, else the agent of that name, refused as a message to it would be.
pub(super) fn item_of(hub: &Hub, who: &str) -> Result<String, Failure> {
    if ["chat:", "pane:", "crewmate:"]
        .iter()
        .any(|p| who.starts_with(p))
    {
        return Ok(who.to_string());
    }
    crate::mail::named(hub, who).map(|row| item(&row))
}

/// The channel commands as the agent `by` sends them.
pub(crate) fn handle_as(hub: &Arc<Hub>, by: By, cmd: Cmd) -> Result<Value, Failure> {
    let me = Me::of(hub, by)?;
    match cmd {
        Cmd::ChannelList { project } => {
            let project = project.map(|p| crate::folders::project_of(&p));
            let mut found: Vec<Channel> = all(hub)
                .into_iter()
                .filter(|c| project.as_ref().is_none_or(|p| &c.project == p))
                .filter(|c| me.member(c).is_some() && me.channel(hub, &c.id).is_ok())
                .collect();
            found.sort_by_key(|c| std::cmp::Reverse(c.updated_ms));
            let channels: Vec<Value> = found.iter().map(|c| view(hub, c)).collect();
            Ok(json!({"channels": channels}))
        }
        Cmd::ChannelGet { id, since } => {
            me.channel(hub, &id)?;
            settle(hub);
            let (c, _) = me.channel(hub, &id)?;
            Ok(with_lines(hub, &c, since.unwrap_or(0)))
        }
        cmd => {
            let reply = {
                let _writing = hub.channels.lock.lock();
                change_as(hub, &me, cmd)?
            };
            if let Some(id) = reply["id"].as_str() {
                changed(hub, id);
            }
            Ok(reply)
        }
    }
}

fn change_as(hub: &Arc<Hub>, me: &Me, cmd: Cmd) -> Result<Value, Failure> {
    let persons = |what: &str| {
        Err(fail(
            FORBIDDEN,
            json!({}),
            format!("only your person {what} a channel"),
        ))
    };
    match cmd {
        Cmd::ChannelList { .. } | Cmd::ChannelGet { .. } => unreachable!("they only read"),
        Cmd::ChannelSend {
            id,
            client_id,
            text,
        } => send_as(hub, me, &id, &client_id, text.trim()),
        Cmd::ChannelCreate {
            project,
            name,
            members,
        } => {
            let made = all(hub)
                .iter()
                .filter(|c| c.by.as_deref() == Some(&me.item))
                .count();
            if made >= MADE_MAX {
                return Err(fail(
                    LIMIT,
                    json!({"max": MADE_MAX}),
                    format!("an agent has {MADE_MAX} channels of its own at most: use one of them"),
                ));
            }
            crate::mail::talking(hub)?;
            let mut items = vec![me.item.clone()];
            for who in &members {
                let item = me.may_add(hub, who)?;
                if key_of(&item) != me.row.key {
                    items.push(item);
                }
            }
            create(hub, &project, &name, &items, Some(me.item.clone()))
        }
        Cmd::ChannelUpdate {
            id,
            name,
            members,
            add,
        } => {
            let (mut c, _) = me.channel(hub, &id)?;
            if name.is_some() || members.is_some() {
                return persons("renames or removes members of");
            }
            if c.by.as_deref().map(key_of).as_deref() != Some(me.row.key.as_str()) {
                return Err(fail(
                    FORBIDDEN,
                    json!({}),
                    "an agent adds members only to a channel it made",
                ));
            }
            let mut items: Vec<String> = c.members.iter().map(|m| m.item.clone()).collect();
            for who in add.unwrap_or_default() {
                items.push(me.may_add(hub, &who)?);
            }
            c.members = members_of(hub, &items, &c.members)?;
            save(hub, &c)?;
            Ok(view(hub, &c))
        }
        Cmd::ChannelLeave { id } => {
            let (mut c, who) = me.channel(hub, &id)?;
            c.members.retain(|m| m.item != who.item);
            c.last.retain(|i| i != &who.item);
            c.pending.retain(|p| {
                let mine = p.member == who.item;
                if mine {
                    crate::mail::channel_stop(hub, &p.mail);
                }
                !mine
            });
            save(hub, &c)?;
            Ok(json!({"id": c.id, "left": true}))
        }
        Cmd::ChannelStop { id, .. } => {
            me.channel(hub, &id)?;
            persons("stops")
        }
        Cmd::ChannelDelete { id } => {
            me.channel(hub, &id)?;
            persons("deletes")
        }
    }
}

fn send_as(hub: &Hub, me: &Me, id: &str, client_id: &str, text: &str) -> Result<Value, Failure> {
    sayable(text)?;
    let (mut c, who) = me.channel(hub, id)?;
    let client_id = format!("{}:{client_id}", me.row.key);
    if c.said.contains(&client_id) {
        return Ok(json!({"id": c.id, "seq": c.seq, "woke": [], "again": true,
            "next": "That message was already posted."}));
    }
    crate::mail::talking(hub)?;
    remember(&mut c, client_id);
    // One in a terminal answers with its own words: what it was asked is answered.
    if who.terminal() {
        c.pending.retain(|p| {
            let mine = p.member == who.item;
            if mine {
                crate::mail::channel_answered(hub, &p.mail);
            }
            !mine
        });
    }
    let posted = post(hub, &mut c, &who, text, me.open)?;
    save(hub, &c)?;
    hub.channels.pending.store(usize::MAX, Ordering::Release);
    let next = next(&c, &who, &posted);
    Ok(json!({"id": c.id, "seq": posted.seq, "woke": posted.woke, "next": next}))
}

/// One sentence on what to do after posting.
fn next(c: &Channel, who: &Member, posted: &Posted) -> String {
    let at = |handles: &[String]| {
        handles
            .iter()
            .map(|h| format!("@{h}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if posted.limited {
        return "The agents reached the limit of answers to each other, so stop here and tell your person."
            .into();
    }
    if let Some((handle, why)) = posted.refused.first() {
        let how = match why.as_str() {
            "crew_closed" => ": your person opens it with `atlas agent crew on`",
            "quiet" => ": your person opens it with `atlas agent quiet off`",
            _ => "",
        };
        return format!("@{handle} was not woken ({why}){how}.");
    }
    if !posted.woke.is_empty() {
        return format!(
            "{} was woken and answers here: read it with atlas_channel_read (atlas channel read {}).",
            at(&posted.woke),
            c.id
        );
    }
    let others: Vec<String> = c
        .members
        .iter()
        .filter(|m| m.item != who.item)
        .map(|m| m.handle.clone())
        .collect();
    format!(
        "Nobody was woken: the others read this with the next thing they are given, so to wake one write its name ({}).",
        at(&others)
    )
}

/// An agent in a terminal answered the message `mail` of the channel `id` with `atlas agent reply`.
pub(crate) fn replied(
    hub: &Hub,
    id: &str,
    mail: &str,
    key: &str,
    text: &str,
) -> Result<Value, Failure> {
    let text = text.trim();
    sayable(text)?;
    let reply = {
        let _writing = hub.channels.lock.lock();
        let mut c = load(hub, id)?;
        let who = c
            .members
            .iter()
            .find(|m| m.key == key)
            .cloned()
            .ok_or_else(|| not_found(id))?;
        crate::mail::talking(hub)?;
        c.pending.retain(|p| p.mail != mail);
        crate::mail::channel_answered(hub, mail);
        let posted = post(hub, &mut c, &who, text, true)?;
        save(hub, &c)?;
        hub.channels.pending.store(usize::MAX, Ordering::Release);
        json!({"id": mail, "state": "answered", "to": c.name, "mail": {"state": "answered"},
            "channel": c.id, "seq": posted.seq, "woke": posted.woke, "next": next(&c, &who, &posted)})
    };
    changed(hub, id);
    Ok(reply)
}
