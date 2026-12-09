//! Test-only: a value that belongs to the hostd of one test. Tests run in one process, each in a runtime of its own,
//! and a hostd runs its tasks inside the runtime of the test that started it. A fake agent set as a process-wide
//! override is therefore run by the task of *any* hostd that starts while it is set (another test's, in the same
//! process), and that test gets a program it never asked for. A value set here is seen only by code running in the
//! runtime that set it; runtime ids are never reused, so a test that panics before clearing leaves nothing another
//! test can read.

use tokio::runtime::{Handle, Id};

pub(crate) struct PerRuntime<T>(parking_lot::Mutex<Vec<(Option<Id>, T)>>);

impl<T: Clone> PerRuntime<T> {
    pub(crate) const fn new() -> Self {
        Self(parking_lot::Mutex::new(Vec::new()))
    }

    fn mine() -> Option<Id> {
        Handle::try_current().ok().map(|h| h.id())
    }

    /// Set (`Some`) or clear (`None`) the value of the runtime this runs in.
    pub(crate) fn set(&self, value: Option<T>) {
        let me = Self::mine();
        let mut all = self.0.lock();
        all.retain(|(id, _)| *id != me);
        if let Some(v) = value {
            all.push((me, v));
        }
    }

    /// The value of the runtime this runs in, if it set one.
    pub(crate) fn get(&self) -> Option<T> {
        let me = Self::mine();
        self.0
            .lock()
            .iter()
            .find_map(|(id, v)| (*id == me).then(|| v.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two tests in one process: each hostd sees only the fake its own test set (the bug: both saw the last one set).
    #[test]
    fn a_value_is_seen_only_by_the_runtime_that_set_it() {
        static V: PerRuntime<&'static str> = PerRuntime::new();
        let rt = || tokio::runtime::Builder::new_multi_thread().build().unwrap();
        let (a, b) = (rt(), rt());
        a.block_on(async { V.set(Some("a")) });
        b.block_on(async { V.set(Some("b")) });
        assert_eq!(a.block_on(async { V.get() }), Some("a"));
        assert_eq!(b.block_on(async { V.get() }), Some("b"));
        // a task of `a` (a worker thread, a blocking thread) reads a's value
        let seen = a.block_on(async {
            let t = tokio::spawn(async { V.get() });
            let u = tokio::task::spawn_blocking(|| V.get());
            (t.await.unwrap(), u.await.unwrap())
        });
        assert_eq!(seen, (Some("a"), Some("a")));
        a.block_on(async { V.set(None) });
        assert_eq!(a.block_on(async { V.get() }), None);
        assert_eq!(b.block_on(async { V.get() }), Some("b"));
    }
}
