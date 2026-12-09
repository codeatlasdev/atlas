//! How many captures one crewmate runs at once (#693).
//!
//! Each capture is a browser (Chromium, WebKit) with its pages: hundreds of MB and a few CPU seconds a cell. They run as the
//! crewmate, in its memory cgroup, so a runaway browser is the crewmate's to pay for, but an agent that asks for several at
//! once (parallel tool calls, a `ui_gate` over many scenarios beside its own `capture`) still queues up work its cgroup
//! has to kill itself over. A capture past the limit **waits** for one of the others to end: the agent's call takes longer,
//! nothing fails. The limit is a constant, [`PER_CREWMATE`], and counts `capture`, `locate` and `ui_gate` together: all
//! three are one runner.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Captures of one crewmate that run at the same time.
pub const PER_CREWMATE: usize = 2;

/// One semaphore per (capture runtime, crewmate user): a crew server has one runtime, and a test that runs its own hostd
/// has its own.
type Limits = HashMap<(PathBuf, String), Arc<Semaphore>>;
static LIMITS: LazyLock<Mutex<Limits>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// A place among the crewmate's running captures, given back when dropped (a cancelled or failed capture included).
pub(crate) async fn acquire(runtime: &Path, user: &str) -> OwnedSemaphorePermit {
    let sem = LIMITS
        .lock()
        .entry((runtime.to_path_buf(), user.to_string()))
        .or_insert_with(|| Arc::new(Semaphore::new(PER_CREWMATE)))
        .clone();
    // The semaphore is never closed.
    sem.acquire_owned()
        .await
        .expect("the limit is never closed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    // Four captures of one crewmate ask together: no more than the limit run, and every one still runs.
    #[tokio::test(flavor = "multi_thread")]
    async fn captures_of_one_crewmate_past_the_limit_wait_their_turn() {
        let (now, peak, done) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let runtime = Path::new("/limit-test/one-crewmate");
        let tasks: Vec<_> = (0..PER_CREWMATE * 2)
            .map(|_| {
                let (now, peak, done) = (now.clone(), peak.clone(), done.clone());
                tokio::spawn(async move {
                    let _place = acquire(runtime, "atlas-cm-aaaaaaaaaaaa").await;
                    let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(n, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    now.fetch_sub(1, Ordering::SeqCst);
                    done.fetch_add(1, Ordering::SeqCst);
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(peak.load(Ordering::SeqCst), PER_CREWMATE);
        assert_eq!(done.load(Ordering::SeqCst), PER_CREWMATE * 2);
    }

    // The limit is per crewmate: one that is full does not hold another back, and a place comes back when it is dropped.
    #[tokio::test(flavor = "multi_thread")]
    async fn another_crewmate_is_not_held_back_and_a_dropped_place_is_free_again() {
        let runtime = Path::new("/limit-test/two-crewmates");
        let mut held = vec![];
        for _ in 0..PER_CREWMATE {
            held.push(acquire(runtime, "atlas-cm-bbbbbbbbbbbb").await);
        }
        let blocked = tokio::time::timeout(
            Duration::from_millis(100),
            acquire(runtime, "atlas-cm-bbbbbbbbbbbb"),
        )
        .await;
        assert!(blocked.is_err(), "a third capture of B must wait");
        let _c = tokio::time::timeout(
            Duration::from_secs(5),
            acquire(runtime, "atlas-cm-cccccccccccc"),
        )
        .await
        .expect("C has places of its own");
        drop(held.pop());
        let _b = tokio::time::timeout(
            Duration::from_secs(5),
            acquire(runtime, "atlas-cm-bbbbbbbbbbbb"),
        )
        .await
        .expect("a place B gave back is free");
    }
}
