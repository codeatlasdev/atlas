//! What the prompt of a task says about where its crewmate sits (#698): the group and its mission, the team, who it
//! reports to, who reports to it, and its charter. Hostd's own sentences around the owner's text; **another crewmate's
//! name only as a quoted label with its id** (`delegation::text::clean_name`), because an agent can rename itself.
//!
//! It says what the structure is and grants nothing: no sentence of it is a permission, and the policy is what binds.
//! A crewmate with no team, manager, reports or charter, in a group with no mission, gets no block at all, so its
//! prompt is byte for byte what it was.

use crate::crew::delegation::text::clean_name;
use crate::crew::store::{Crewmate, CrewStore};

/// Reports named in the block; the rest are counted.
const MAX_REPORTS: usize = 5;

/// Owner text on one line: its whitespace collapsed, nothing else changed.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn labelled(store: &CrewStore, id: &str) -> String {
    let name = store
        .load_crewmate(id)
        .map(|c| clean_name(&c.name))
        .unwrap_or_default();
    format!("\"{name}\" (id {id})")
}

/// The block for `crewmate`, `None` when it has nothing to say.
pub(super) fn block(store: &CrewStore, crewmate: &Crewmate) -> Option<String> {
    let snap = store.org_snapshot();
    let org = snap.org(&crewmate.id);
    let group = store.group_of_crewmate(&crewmate.id);
    let reports = snap.reports_of(&crewmate.id);
    let mission = group.as_ref().and_then(|g| g.mission.as_deref());
    if org.is_empty() && reports.is_empty() && mission.is_none() {
        return None;
    }
    let mut lines: Vec<String> = vec![];
    if let Some(g) = &group {
        let mut line = format!("Your group is \"{}\"", clean_name(&g.name));
        if let Some(m) = mission {
            line.push_str(&format!(" (its mission: {})", one_line(m)));
        }
        lines.push(line + ".");
    }
    if let (Some(g), Some(team)) = (&group, &org.team)
        && let Ok(team) = store.load_team_in(&g.id, team)
    {
        let mut line = format!("Your team is \"{}\"", clean_name(&team.name));
        if let Some(m) = &team.mission {
            line.push_str(&format!(" (its mission: {})", one_line(m)));
        }
        lines.push(line + ".");
    }
    if let Some(manager) = &org.reports_to {
        lines.push(format!("You report to {}.", labelled(store, manager)));
    }
    if !reports.is_empty() {
        let named: Vec<String> = reports
            .iter()
            .take(MAX_REPORTS)
            .map(|r| labelled(store, r))
            .collect();
        let more = reports.len().saturating_sub(MAX_REPORTS);
        let tail = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        lines.push(format!("You manage {}{tail}.", named.join(", ")));
    }
    if let Some(c) = &org.charter {
        let mut parts = vec![];
        if let Some(m) = &c.mission {
            parts.push(one_line(m));
        }
        if !c.owns.is_empty() {
            parts.push(format!("You own: {}.", c.owns.join(", ")));
        }
        if let Some(e) = &c.escalation {
            parts.push(format!("When to stop and ask: {}", one_line(e)));
        }
        lines.push(format!("Your charter: {}", parts.join(" ")));
    }
    Some(lines.join("\n"))
}
