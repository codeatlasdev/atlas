//! The seconds a task waits for a person (`Task::waited_s`), counted where a task's state is written
//! ([`tasklog`](super::tasklog)).
//!
//! A task waits for a person while it is parked on a card (`waiting_action`: a question, a budget stop, a delegation
//! the policy holds, an uncertain call, ...), while a tool call is held for an answer (`run.waiting_on` is `approval`)
//! and while an `ask_user` question is open (`input`). It does not wait for a person while it waits for a delegated
//! task (`child`): that is another agent's work.
//!
//! The count is a function of two stored records: when the new one says the task waits and the old one did not, a wait
//! began ([`Task::waiting_since`]); when the old one says it waited and the new one does not, the time between is added.
//! Everything else keeps the old record's numbers, so the runner's own copy of a task (which never touches these two
//! fields) cannot undo a count when it is written back.

use super::{Task, TaskState, WaitKind};

/// Whether `t` waits for a person right now.
pub(super) fn waiting_for_person(t: &Task) -> bool {
    match t.state {
        TaskState::WaitingAction => true,
        TaskState::Queued | TaskState::Running => t
            .run
            .waiting_on
            .as_ref()
            .is_some_and(|w| matches!(w.kind, WaitKind::Approval | WaitKind::Input)),
        TaskState::Done | TaskState::Failed | TaskState::Cancelled => false,
    }
}

/// `(waited_s, waiting_since)` for `next`, about to be written over `prev` (the stored record, if there is one) at `now`.
/// A stored task that never had its waits counted (`waited_s` absent: it began before the count existed, or an older hostd
/// wrote it last) stays uncounted: a count that missed the waits before it would pass for a measurement.
pub(super) fn fold(prev: Option<&Task>, next: &Task, now: u64) -> (Option<u64>, Option<u64>) {
    let waiting = waiting_for_person(next);
    let Some(prev) = prev else {
        return (next.waited_s, next.waiting_since.or(waiting.then_some(now)));
    };
    let Some(waited) = prev.waited_s else {
        return (None, None);
    };
    match (waiting, prev.waiting_since) {
        (true, since) => (Some(waited), since.or(Some(now))),
        (false, Some(since)) => (Some(waited + now.saturating_sub(since)), None),
        (false, None) => (Some(waited), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::store::WaitingOn;

    fn task(state: TaskState) -> Task {
        let mut t = Task::new("test", "p");
        t.state = state;
        t
    }

    fn written(prev: Option<&Task>, mut next: Task, now: u64) -> Task {
        (next.waited_s, next.waiting_since) = fold(prev, &next, now);
        next
    }

    // A card, then its answer: the seconds between are the wait, whichever copy of the task is written.
    #[test]
    fn the_seconds_on_a_card_are_counted_when_it_is_answered() {
        let running = written(None, task(TaskState::Running), 100);
        let parked = written(Some(&running), task(TaskState::WaitingAction), 110);
        assert_eq!(
            (parked.waited_s, parked.waiting_since),
            (Some(0), Some(110))
        );
        // The runner writes back its own copy, which knows nothing of the wait: the count is the stored one's.
        let stale = written(Some(&parked), task(TaskState::WaitingAction), 150);
        assert_eq!((stale.waited_s, stale.waiting_since), (Some(0), Some(110)));
        let answered = written(Some(&stale), task(TaskState::Running), 200);
        assert_eq!(
            (answered.waited_s, answered.waiting_since),
            (Some(90), None)
        );
    }

    #[test]
    fn two_waits_add_up_and_a_cancel_ends_one() {
        let a = written(None, task(TaskState::Running), 0);
        let a = written(Some(&a), task(TaskState::WaitingAction), 10);
        let a = written(Some(&a), task(TaskState::Running), 40);
        let a = written(Some(&a), task(TaskState::WaitingAction), 50);
        let a = written(Some(&a), task(TaskState::Cancelled), 55);
        assert_eq!((a.waited_s, a.waiting_since), (Some(35), None));
    }

    // A held tool call and an open question are waits for a person; a wait for a child task is not.
    #[test]
    fn a_held_call_and_a_question_wait_for_a_person_and_a_child_does_not() {
        let with = |w: WaitingOn| {
            let mut t = task(TaskState::Running);
            t.run.waiting_on = Some(w);
            t
        };
        assert!(waiting_for_person(&with(WaitingOn::approval("r"))));
        assert!(waiting_for_person(&with(WaitingOn::input("q"))));
        assert!(!waiting_for_person(&with(WaitingOn::child("c"))));
        assert!(!waiting_for_person(&task(TaskState::Running)));
        assert!(!waiting_for_person(&task(TaskState::Done)));
    }

    // A task first written already parked (a delegation the policy holds) starts counting at once.
    // A task whose waits were never counted is not counted from the middle: that would be a number that looks measured.
    #[test]
    fn a_task_that_began_uncounted_stays_uncounted() {
        let mut old = task(TaskState::Running);
        old.waited_s = None;
        let parked = written(Some(&old), task(TaskState::WaitingAction), 10);
        let answered = written(Some(&parked), task(TaskState::Running), 99);
        assert_eq!((answered.waited_s, answered.waiting_since), (None, None));
    }

    #[test]
    fn a_task_born_parked_counts_from_its_first_record() {
        let born = written(None, task(TaskState::WaitingAction), 500);
        assert_eq!(born.waiting_since, Some(500));
    }
}
