//! What an agent may do with the crew of a person's computer: rights follow the power it already has.

use std::sync::Arc;

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::Mode;
use crate::crew::members::{self, Ability, Role, ability_of};
use crate::protocol::{APPROVAL_FORBIDDEN, Failure, HostCmd};
use crate::server::Hub;

#[cfg(test)]
mod tests;

/// Who is on a connection that may not be the person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asker {
    /// A local agent, at the level the mail ranks it (`mail::power`: 0 asks, 1 edits, 2 bypass); `None`: its mode is
    /// not known.
    Agent(Option<u8>),
    /// A crewmate's own process, at its crewmate's level.
    Crewmate(Option<u8>),
}

/// What [`rights`] reads of this computer's crew.
pub(crate) struct Crew {
    /// A crew server: its own crew commands are decided by its members' roles, not here.
    pub server: bool,
    /// Whether crewmates already live here.
    pub hosting: bool,
    /// Every crewmate and its level.
    pub mates: Vec<(String, u8)>,
    /// The level a crewmate made without a mode gets.
    pub default_level: u8,
}

/// Whether the command hands somebody a way in: a device, a person, a token, a chat that answers cards.
fn hands_out_reach(cmd: &HostCmd) -> bool {
    match cmd {
        HostCmd::MobileDevices {} | HostCmd::MobileActivity { .. } | HostCmd::InviteList {} => {
            false
        }
        HostCmd::CrewAguiTokenCreate { .. } | HostCmd::CrewTelegramLink { .. } => true,
        _ => ability_of(cmd) == Ability::Members,
    }
}

/// Whether a `see` command changes something.
fn writes(cmd: &HostCmd) -> bool {
    matches!(
        cmd,
        HostCmd::PushRegister { .. }
            | HostCmd::PushUnregister { .. }
            | HostCmd::MemberPrefsSet { .. }
            | HostCmd::MemberLeave {}
            | HostCmd::MemberDeviceRevoke { .. }
    )
}

/// Whether who asks matters for `cmd`: most requests are answered without reading the process table.
fn needs_asker(cmd: &HostCmd, crew_server: bool) -> bool {
    if hands_out_reach(cmd) || matches!(cmd, HostCmd::CrewHostStart {}) {
        return true;
    }
    !crew_server
        && match ability_of(cmd) {
            // `Computer` is the computer itself, which an agent's own shell already has; a relayed crew command is not.
            Ability::Computer => matches!(cmd, HostCmd::CrewCall { .. }),
            Ability::See => writes(cmd),
            _ => true,
        }
}

/// The code a refusal of `cmd` carries, which every screen has words for. A card, a mode and whatever a crewmate's own
/// process is refused: `crew.approval.forbidden`, as [`super::owner_only`] says it. Anything else an agent is refused:
/// `crew.member.forbidden`, the crew's "that needs the owner", naming the ability.
fn refused_as(asker: Asker, cmd: &HostCmd) -> (&'static str, Value) {
    let ability = match cmd {
        // Filed under the computer for its members; to an agent it is the start of the crew.
        HostCmd::CrewHostStart {} => Ability::Crew,
        _ => ability_of(cmd),
    };
    if matches!(asker, Asker::Crewmate(_))
        || ability == Ability::Answer
        || matches!(cmd, HostCmd::CrewmateSetApproval { .. })
    {
        return (APPROVAL_FORBIDDEN, json!({}));
    }
    (
        members::FORBIDDEN,
        json!({"role": Role::Operator.name(), "needs": Role::Owner.name(), "ability": ability.name()}),
    )
}

/// The one decision of what an agent may do with the crew: rights follow the power it already has. In Bypass it acts as
/// the person. Otherwise (or when its mode is not known) it may look and give work, which only looks
/// (`crew::read_only`) when the crewmate may do more than it; it may make a crewmate no stronger than itself; everything
/// else is a person's. `ability_of` names every command, so a new one does not compile without a place here.
pub(crate) fn rights(asker: Asker, cmd: &mut HostCmd, crew: &Crew) -> Result<(), Coded> {
    if !needs_asker(cmd, crew.server) {
        return Ok(());
    }
    let (code, args) = refused_as(asker, cmd);
    let person_does = |what: &str| {
        Coded::new(
            code,
            args.clone(),
            format!("an agent that is not in Bypass cannot do this: a person does it, {what}"),
        )
    };
    let (level, mate_process) = match asker {
        Asker::Agent(level) => (level, false),
        Asker::Crewmate(level) => (level, true),
    };
    // A crewmate hands out no reach, whatever its mode: it is not the person.
    if mate_process && hands_out_reach(cmd) {
        return Err(person_does("in Atlas, Settings, Devices"));
    }
    if level == Some(2) {
        return Ok(());
    }
    let level = level.unwrap_or(0);
    if hands_out_reach(cmd) {
        return Err(person_does(
            "in Atlas, Settings, Devices, or with `atlas hostd --mobile-pair` in their own terminal",
        ));
    }
    // A crewmate that is not found may do anything, as far as this knows.
    let of = |id: &str| {
        crew.mates
            .iter()
            .find(|(m, _)| m == id)
            .map_or(2, |(_, l)| *l)
    };
    let elsewhere = "on the crewmate's page in Atlas, or with `atlas crew` in their own terminal";
    match cmd {
        HostCmd::CrewHostStart {} if crew.hosting => Ok(()),
        HostCmd::CrewHostStart {} => Err(person_does(
            "once, with Recruit in Atlas or `atlas crew create` in their own terminal",
        )),
        HostCmd::CrewmateTask { id, read_only, .. } => {
            *read_only |= level < of(id);
            Ok(())
        }
        // The first mate takes it, and that message cannot be marked to only look.
        HostCmd::CrewSend { .. } if crew.mates.iter().all(|(_, l)| *l <= level) => Ok(()),
        HostCmd::CrewSend { .. } => Err(person_does(
            "or name the crewmate (`crewmate_task`), whose task then only looks",
        )),
        HostCmd::CrewmateAttachmentPut { .. } => Ok(()),
        HostCmd::CrewmateCreate {
            approval,
            mode,
            engine,
            group: None,
            agui: None,
            ..
        } => {
            let cannot_ask = engine
                .as_ref()
                .is_some_and(|e| !crate::crew::engine::decides(&e.kind));
            let asked = [mode.as_deref(), approval.as_deref()]
                .into_iter()
                .flatten()
                .map(|m| Mode::parse(m).map_or(2, crate::mail::crewmates::level))
                .max();
            let made = asked.unwrap_or(if cannot_ask { 2 } else { crew.default_level });
            if made <= level && !(cannot_ask && level < 2) {
                Ok(())
            } else {
                Err(person_does(
                    "with Recruit in Atlas or `atlas crew create` in their own terminal; this agent may only create one \
                     in its own mode or a stricter one",
                ))
            }
        }
        HostCmd::CrewCall {
            cmd: name, args, ..
        } => relayed(asker, name, args, person_does(elsewhere)),
        _ => Err(person_does(elsewhere)),
    }
}

/// [`rights`] for a command relayed to a crew server, whose crewmates' modes are not known here: what it would take as
/// the strongest of them.
fn relayed(asker: Asker, name: &str, args: &mut Value, unreadable: Coded) -> Result<(), Coded> {
    let mut inner = HostCmd::crew_inner(name, args).map_err(|_| unreadable)?;
    let there = Crew {
        server: false,
        hosting: true,
        mates: Vec::new(),
        default_level: 2,
    };
    rights(asker, &mut inner, &there)?;
    if let HostCmd::CrewmateTask {
        read_only: true, ..
    } = inner
    {
        args["read_only"] = true.into();
    }
    Ok(())
}

/// [`rights`] for the connection `conn`: nothing for a person's.
pub(crate) async fn local_rights(
    hub: &Arc<Hub>,
    conn: u64,
    cmd: &mut HostCmd,
) -> Result<(), Failure> {
    if !needs_asker(cmd, hub.crew_host) {
        return Ok(());
    }
    let level = crate::mail::crewmates::level;
    let asker = if let Some(id) = hub.origin_of(conn).strip_prefix("crewmate:") {
        Asker::Crewmate(hub.crew.store.load_crewmate(id).ok().map(|c| level(c.mode)))
    } else {
        match crate::mail::power(hub, conn).await {
            None => return Ok(()),
            Some(power) => Asker::Agent(power),
        }
    };
    let crew = Crew {
        server: hub.crew_host,
        hosting: hub.hosts_crew(),
        mates: hub
            .crew
            .store
            .list_crewmates()
            .into_iter()
            .map(|c| (c.id, level(c.mode)))
            .collect(),
        default_level: level(hub.crew.store.load_crew_settings().default_approval),
    };
    rights(asker, cmd, &crew).map_err(Failure::from)
}
