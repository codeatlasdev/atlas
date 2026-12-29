//! Who is recorded as holding a terminal ([`super::own_all`]).

use super::Session;
use super::tests::sh;

// #1568, review N1: a program that ended while hostd was away left its pid to a stranger, which was then recorded as
// the terminal's root and ended with it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_reused_pid_is_never_recorded_as_a_terminals_root() {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = tempfile::tempdir().unwrap();
    let scroll = dir.path().join("scrollback");
    std::fs::create_dir(&scroll).unwrap();
    let s = Session::spawn(sh("sleep 30"), &scroll).unwrap();
    let all = std::slice::from_ref(&s);
    let roots =
        || atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(&scroll)).roots();
    // The spawn's own record would hide what `own_all` writes.
    std::fs::remove_dir_all(crate::paths::hygiene_base(&scroll).join("hygiene")).unwrap();
    // As if the pid were another process's by now: it did not start when this terminal's program did.
    s.born.fetch_add(1, SeqCst);
    super::own_all(dir.path(), &scroll, all);
    let stranger = roots().len();
    s.born.fetch_sub(1, SeqCst);
    super::own_all(dir.path(), &scroll, all);
    let own = roots().len();
    s.signal("KILL").unwrap();
    assert_eq!((stranger, own), (0, 1));
}
