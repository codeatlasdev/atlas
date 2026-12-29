//! #1568: what the keeper's reviews found in the terminals.

use std::time::Duration;

use super::Session;
use super::tests::{quiet_session_with_scrollback, sh};

// #1568: with no file open (full disk, no descriptor left) the rewrite replaced the one on disk with nothing.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_rewrite_without_an_open_file_writes_what_the_ring_holds() {
    let dir = tempfile::tempdir().unwrap();
    let s = quiet_session_with_scrollback(dir.path(), b"");
    let bin = super::bin_path(dir.path(), &s.id);
    let _ = s.output(b"kept;");
    {
        let mut b = s.buf.lock();
        b.file = None;
        b.file_len = super::stream::FILE_MAX;
    }
    let _ = s.output(b"fresh;");
    for _ in 0..6000 {
        if s.buf.lock().trim.is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    s.signal("KILL").unwrap();
    assert_eq!(std::fs::read(&bin).unwrap(), b"kept;fresh;");
}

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
    // A registry of its own: the spawn's record, still being written to its own, would hide what `own_all` writes.
    let clean = tempfile::tempdir().unwrap();
    let scroll = clean.path().join("scrollback");
    std::fs::create_dir(&scroll).unwrap();
    let roots =
        || atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(&scroll)).roots();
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

// #1568: a line of a program that prints now and then waited a millisecond before it was written, and a `kill -9` of hostd
// in between lost it (7 to 11 of 300 kills, measured on Linux). It is written as soon as it was read.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_line_after_a_pause_is_on_disk_as_soon_as_it_was_read() {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let dir = tempfile::tempdir().unwrap();
    let s = quiet_session_with_scrollback(dir.path(), b"");
    let bin = super::bin_path(dir.path(), &s.id);
    let (out, mut program) = std::io::pipe().unwrap();
    let fd = out.as_raw_fd();
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let reading = std::thread::spawn({
        let s = s.clone();
        move || super::stream::read_loop(&s, Box::new(out), Box::new(|| None), Some(fd), &tx)
    });
    let late = std::thread::spawn(move || {
        let mut late = 0;
        for i in 1..=40 {
            std::thread::sleep(Duration::from_millis(5));
            program.write_all(b"line\n").unwrap();
            rx.blocking_recv().expect("the line was read");
            // Well inside the millisecond it used to wait.
            std::thread::sleep(Duration::from_micros(200));
            late += usize::from(std::fs::metadata(&bin).unwrap().len() < i * 5);
        }
        drop(program);
        while rx.blocking_recv().is_some() {}
        late
    })
    .join()
    .unwrap();
    reading.join().unwrap();
    s.signal("KILL").unwrap();
    // A machine under load stops the reader now and then; it used to be late with nearly every line.
    assert!(late <= 10, "{late} of 40 lines were not written yet");
}
