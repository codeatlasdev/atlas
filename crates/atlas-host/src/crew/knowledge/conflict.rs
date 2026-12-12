//! Records of one scope that disagree, said without a model: a writer **states** that a record is replaced
//! (`supersedes`), and hostd **flags** a new record that says something close to an active one in other words.
//!
//! **Supersedes** is a retraction with a successor: the older record is retracted in the same write that stores the new one
//! (so no reader ever sees both), by the rules of `knowledge_retract`: the writer's own record, in the new record's scope,
//! from a task no stranger's text stands behind. A new record that waits for the owner retracts the older one only when
//! the owner approves it.
//!
//! **Overlap** is how a record that was *not* stated to replace anything is told to be about the same thing as an active
//! one: the words that can tell texts apart (`prompt::words`, the same ones that rank a search: lower case, four letters
//! or more) that the two share are at least [`MIN_SHARED`] **and** at least half of the smaller text's words.
//! The count keeps two short sentences that share a noun or two apart; the share of the *smaller* text keeps two long
//! records that happen to share a few words apart, and still catches a short correction of a long record (or the other
//! way round). A flag costs the
//! owner a look and changes what nobody reads, so the rule leans to the side of missing a pair (`use bun` against `use
//! npm` shares no word of four letters) rather than to the side of a queue the owner stops reading; the `supersedes`
//! the writer states is the precise path, this is the net under it.

use std::collections::HashSet;
use std::io;

use super::prompt::words;
use super::record::{Decided, Record, Status, same_fact_key};
use super::store::Tx;
use crate::crew::actor::Actor;

/// The fewest words two texts share to be flagged.
pub(crate) const MIN_SHARED: usize = 3;
/// A record names at most this many others it overlaps.
pub(crate) const MAX_CONFLICTS: usize = 5;

fn overlaps(a: &HashSet<String>, b: &HashSet<String>) -> bool {
    let shared = a.intersection(b).count();
    shared >= MIN_SHARED && shared * 2 >= a.len().min(b.len())
}

/// The ids of the active, unexpired records of `here` that `text` overlaps without saying the same thing. `own` is the
/// record being checked (never its own conflict) and `skip` the one it replaces (a record that is about to go is no
/// contradiction), oldest first.
pub(crate) fn against(
    here: &[Record],
    own: &str,
    skip: Option<&str>,
    text: &str,
    now: u64,
) -> Vec<String> {
    let mine = words(text);
    let same = same_fact_key(text);
    here.iter()
        .filter(|r| r.id != own && Some(r.id.as_str()) != skip && r.readable(now))
        .filter(|r| same_fact_key(&r.text) != same && overlaps(&mine, &words(&r.text)))
        .take(MAX_CONFLICTS)
        .map(|r| r.id.clone())
        .collect()
}

/// `old` retracted because `by` replaced it, written under the lock the caller holds.
pub(crate) fn retire(
    tx: &Tx,
    mut old: Record,
    by: Actor,
    successor: &str,
    now: u64,
) -> io::Result<Record> {
    old.decided = Some(Decided {
        by,
        ts: now,
        reason: Some(super::SUPERSEDED.to_string()),
        from: Some(old.status),
    });
    old.set_superseded_by(successor);
    old.status = Status::Retracted;
    old.rev += 1;
    old.updated = now;
    tx.append(&old, now)?;
    Ok(old)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(s: &str) -> HashSet<String> {
        words(s)
    }

    #[test]
    fn a_correction_of_the_same_subject_overlaps_and_a_neighbour_does_not() {
        let old = "Deploys go through the staging queue first.";
        // Said otherwise, the same subject: four of the five words.
        assert!(overlaps(
            &ws(old),
            &ws("Deploys no longer go through the staging queue; push straight to production.")
        ));
        // Another subject that shares the word "queue" and "staging": two words are not enough.
        assert!(!overlaps(
            &ws(old),
            &ws("The staging cluster runs its own queue of jobs.")
        ));
        // Two long records that share three words among a dozen each are two subjects.
        assert!(!overlaps(
            &ws(
                "Deploys follow the release checklist: tag the commit, build the images, announce in the channel."
            ),
            &ws(
                "Release maintenance happens monthly: drain the workers, rotate credentials, restart dashboards, and commit deploys schedule."
            )
        ));
        // A short correction of a long record overlaps: three of its four words are in it.
        assert!(overlaps(
            &ws("Deploys go through the staging queue."),
            &ws(
                "Release checklist: tag the commit, build the images, announce, and deploys follow only after the staging queue is empty."
            )
        ));
        assert!(!overlaps(&ws(""), &ws("")));
    }
}
