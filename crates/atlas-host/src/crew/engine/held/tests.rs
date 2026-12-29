use super::*;

// Condition a: a journal that does not fit its mark is not taken up.
#[test]
fn a_mark_past_the_output_or_inside_a_line_is_torn() {
    let dir = tempfile::tempdir().unwrap();
    let t = dir.path();
    std::fs::write(file(t, "a", "out"), "one\ntwo\n\0\0").unwrap();
    std::fs::write(file(t, "a", "applied"), 4u64.to_le_bytes()).unwrap();
    assert_eq!(journaled(t, "a").unwrap(), (b"one\ntwo\n".to_vec(), 4));
    for torn in [2u64, 99] {
        std::fs::write(file(t, "a", "applied"), torn.to_le_bytes()).unwrap();
        assert!(journaled(t, "a").is_err(), "{torn}");
    }
    std::fs::write(file(t, "a", "applied"), [1u8; 3]).unwrap();
    assert!(journaled(t, "a").is_err());
}

// Condition c: the journal is hostd's user's alone and a link in its place is never followed.
#[test]
fn a_journal_is_private_and_no_link_is_followed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.out");
    open(&path, true).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let victim = dir.path().join("victim");
    std::fs::write(&victim, "kept").unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&victim, &path).unwrap();
    assert!(open(&path, false).is_err());
    open(&path, true).unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "kept");
}

// Condition c: what a turn's journal may never hold.
#[test]
fn secrets_are_written_over_in_place() {
    let mut line = b"a s3cr3t-value b s3cr3t-value\n".to_vec();
    assert!(redact(&mut line, &["s3cr3t-value".into(), "ab".into()]));
    assert_eq!(line, b"a ************ b ************\n");
}

// The crew server E2E: a reply said `value=***************`, not which secret the agent had printed. The audit puts the name
// there, so the line it gets still has the value; the disk never does.
#[test]
fn a_line_loses_its_secrets_on_disk_and_only_the_unnamed_ones_for_its_reader() {
    let secrets = Secrets {
        hide: vec!["s3cr3t-value".into(), "turn-secret".into()],
        unnamed: vec!["turn-secret".into()],
    };
    let mut line = b"s3cr3t-value turn-secret\n".to_vec();
    let disk = secrets.split(&mut line).unwrap();
    assert_eq!(disk, b"************ ***********\n");
    assert_eq!(line, b"s3cr3t-value ***********\n");
    assert_eq!(secrets.split(&mut b"nothing here\n".to_vec()), None);
}

// A helper that restarted answers "unknown session" for an engine that still runs: that is no exit.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_the_helper_forgot_is_followed_until_its_process_is_gone() {
    use crate::crew::spawn::protocol::{Mode, SpawnReq};
    let r = crate::crew::spawn::testing::rig();
    r.engine("claude", "exec /bin/sleep 600");
    let req = SpawnReq {
        user: crate::crew::spawn::testing::USER.into(),
        argv: vec!["claude".into()],
        env: Default::default(),
        cwd: r.work().to_string_lossy().into_owned(),
        mode: Mode::Pipe,
        cols: 80,
        rows: 24,
        task: None,
    };
    let (spawned, _held) = r.client.spawn(&req).unwrap();
    let start = atlas_core::procs::start_time(spawned.pid).unwrap();
    let mut exit = wait_session(r.client.clone(), spawned.session + 100, spawned.pid, start);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(exit.try_recv().is_err(), "a live engine was taken for gone");
    r.client
        .signal(spawned.session, atlas_core::sys::SIGKILL)
        .unwrap();
    r.client.wait_exit(spawned.session);
    let code = tokio::time::timeout(Duration::from_secs(10), exit).await;
    assert_eq!(code.unwrap().unwrap(), None);
}

// An AG-UI turn is a remote agent's: there is no process to hold.
#[test]
fn only_turns_with_a_process_are_held() {
    for kind in ["claude", "omp", "codex", "opencode"] {
        assert!(holds_engine(kind), "{kind}");
    }
    assert!(!holds_engine("agui"));
}
