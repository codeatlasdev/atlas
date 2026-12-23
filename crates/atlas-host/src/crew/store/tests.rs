//! The store's on-disk contract: where crewmates live, and that servers that ran them as "bots"
//! keep every one of them after the rename.

use super::*;

fn legacy_crewmate_json(id: &str) -> String {
    // A `bot.json` as the pre-Crew hostd wrote it: no `crewmate_id`, a bot-chain trigger.
    serde_json::json!({
        "id": id, "name": "Jorge", "role": "r", "agent": "claude", "approval": "auto",
        "triggers": [{
            "id": "t1", "kind": {"type": "bot", "from_bot": "other", "on": "done"},
            "enabled": true, "prompt": "p",
        }],
        "created_at": 1,
    })
    .to_string()
}

// Luan's servers keep every crewmate in `<dir>/bots/<id>/`: the first start after the update
// must find them under `<dir>/crew/`, with their tasks and memory.
#[test]
fn a_store_dir_under_the_old_name_is_adopted_with_every_crewmate() {
    let t = tempfile::tempdir().unwrap();
    let old = t.path().join("bots/abc");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("bot.json"), legacy_crewmate_json("abc")).unwrap();
    std::fs::write(old.join("memory.md"), "likes tabs").unwrap();

    let store = CrewStore::new(t.path());

    assert!(!t.path().join("bots").exists());
    let list = store.list_crewmates();
    assert_eq!(list.len(), 1, "the crewmate survived the move");
    assert_eq!(list[0].name, "Jorge");
    assert_eq!(store.read_memory("abc"), "likes tabs");
}

#[test]
fn a_store_that_only_has_the_new_dir_is_used_as_is() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    store.save_crewmate(&sample("new1")).unwrap();

    let again = CrewStore::new(t.path());

    assert_eq!(again.list_crewmates().len(), 1);
    assert!(!t.path().join("bots").exists());
}

// Both present: the new dir is the truth; the old one stays for a human, never merged.
#[test]
fn with_both_dirs_the_new_one_wins_and_the_old_is_left_untouched() {
    let t = tempfile::tempdir().unwrap();
    let old = t.path().join("bots/old1");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("bot.json"), legacy_crewmate_json("old1")).unwrap();
    CrewStore::new(t.path()); // nothing yet: this adopts the old dir...
    std::fs::create_dir_all(t.path().join("bots/old2")).unwrap(); // ...and a stray one reappears
    std::fs::write(
        t.path().join("bots/old2/bot.json"),
        legacy_crewmate_json("old2"),
    )
    .unwrap();

    let store = CrewStore::new(t.path());

    let ids: Vec<_> = store.list_crewmates().into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["old1"], "only the new dir is read");
    assert!(
        t.path().join("bots/old2/bot.json").exists(),
        "old dir untouched"
    );
}

// A crewmate file still named `bot.json` (adopted dir) loads; the next save writes the new name
// and no stale copy is left to shadow later edits.
#[test]
fn a_legacy_bot_json_loads_and_is_replaced_on_the_next_save() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    let dir = store.crewmate_dir("abc");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bot.json"), legacy_crewmate_json("abc")).unwrap();

    let mut c = store.load_crewmate("abc").unwrap();
    c.name = "Renamed".into();
    store.save_crewmate(&c).unwrap();

    assert!(dir.join("crewmate.json").exists());
    assert!(!dir.join("bot.json").exists(), "no stale legacy file");
    assert_eq!(store.load_crewmate("abc").unwrap().name, "Renamed");
}

// The bot-chain trigger of a stored `bot.json` is `{"type":"bot","from_bot":…}`; the new wire is
// `{"type":"crewmate","from_crewmate":…}`. Old data loads, and is written back in the new shape.
#[test]
fn a_stored_bot_chain_trigger_loads_and_is_written_in_the_new_shape() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    let dir = store.crewmate_dir("abc");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bot.json"), legacy_crewmate_json("abc")).unwrap();

    let c = store.load_crewmate("abc").unwrap();
    assert!(matches!(
        &c.triggers[0].kind,
        TriggerKind::Crewmate { from_crewmate, on } if from_crewmate == "other" && on == "done"
    ));
    let v = serde_json::to_value(&c.triggers[0].kind).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"type": "crewmate", "from_crewmate": "other", "on": "done"})
    );
}

// Usage records are served with the owning crewmate's id under the wire key `crewmate_id`.
#[test]
fn usage_records_carry_crewmate_id() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    store.save_crewmate(&sample("abc")).unwrap();
    store
        .append_usage("abc", "claude", 5, &UsageRecord::default())
        .unwrap();

    let recs = store.read_usage(None, 0);

    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0]["crewmate_id"], "abc");
    assert!(recs[0].get("bot_id").is_none());
}

fn sample(id: &str) -> Crewmate {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": "n", "role": "r", "agent": "claude", "approval": "auto", "created_at": 1,
    }))
    .unwrap()
}

// CrewSettings: default has short_replies=true, explicit false parses correctly.
#[test]
fn crew_settings_parse_with_explicit_strings() {
    let default: CrewSettings = serde_json::from_str("{}").unwrap();
    assert!(default.short_replies, "default must be true");
    assert!(default.short_replies_model.is_none());

    let off: CrewSettings = serde_json::from_str(r#"{"short_replies": false}"#).unwrap();
    assert!(!off.short_replies);

    let with_model: CrewSettings =
        serde_json::from_str(r#"{"short_replies": true, "short_replies_model": "my-model"}"#)
            .unwrap();
    assert_eq!(with_model.short_replies_model.as_deref(), Some("my-model"));
}

// CrewSettings round-trip through the store.
#[test]
fn crew_settings_store_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    // Default: short_replies=true when no file exists.
    let loaded = store.load_crew_settings();
    assert!(loaded.short_replies);
    // Save false and reload.
    let settings = CrewSettings {
        short_replies: false,
        short_replies_model: None,
        paused: true,
        ..Default::default()
    };
    store.save_crew_settings(&settings).unwrap();
    let reloaded = store.load_crew_settings();
    assert!(!reloaded.short_replies);
    assert!(reloaded.paused, "paused is stored with the settings");
}

fn image(name: &str) -> super::super::attachments::Attachment {
    super::super::attachments::Attachment {
        name: name.into(),
        mime: "image/png".into(),
        bytes_len: 1,
        sha256: "0".repeat(64),
        path: format!(".atlas/attachments/t/{name}"),
        source: "agent".into(),
    }
}

// Incident (main CI, 2026-11-14): `prove_ui::the_agent_can_mark_its_task_ui_and_the_gate_then_applies` ended
// `done` instead of held for captures. The agent's `set_ui` hook route appended the task with `ui: true`; the
// runner, holding its own copy from before (`ui: false`), then appended that copy on the next title or step,
// and the last line won. Hook routes own `ui`, the agent's captures and the open question: a runner snapshot
// must never take them back, whatever the order.
#[test]
fn a_runner_snapshot_never_erases_what_hook_routes_recorded() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    let task = Task::new("test", "tweak the layout");
    store.append_task("c", &task).unwrap();
    let runner_copy = task.clone();

    store
        .update_task("c", &task.id, |t| {
            t.ui = true;
            t.attachments.push(image("after.png"));
            t.ask = Some(AskRequest {
                id: "a1".into(),
                question: "which one?".into(),
                options: vec![],
                allow_text: true,
                answered: None,
                answered_by: None,
                member: None,
            });
            Ok(())
        })
        .unwrap()
        .expect("the task exists");

    let mut runner_copy = runner_copy;
    runner_copy.state = TaskState::Running;
    runner_copy.title = Some("Changing the layout".into());
    store.append_runner_state("c", &runner_copy).unwrap();

    let stored = store
        .read_tasks("c", 10)
        .into_iter()
        .find(|s| s.id == task.id)
        .unwrap();
    assert!(stored.ui, "the ui mark survives the runner's write");
    assert_eq!(stored.attachments.len(), 1, "the capture survives");
    assert_eq!(
        stored.ask.as_ref().map(|a| a.id.as_str()),
        Some("a1"),
        "the open question survives"
    );
    assert_eq!(
        stored.title.as_deref(),
        Some("Changing the layout"),
        "the runner's own fields are its own"
    );
    assert_eq!(stored.state, TaskState::Running);
}

// The same class between two hook routes: each reads the task, changes it and appends it. Interleaved,
// the second append was built from a read that predates the first, and the first change was lost.
#[test]
fn concurrent_updates_of_one_task_all_land() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().to_path_buf();
    let task = Task::new("test", "p");
    CrewStore::new(&base).append_task("c", &task).unwrap();
    let threads: Vec<_> = (0..16)
        .map(|i| {
            let (base, id) = (base.clone(), task.id.clone());
            std::thread::spawn(move || {
                // A store per thread, like separate handlers: the guard must not live in one instance.
                CrewStore::new(&base)
                    .update_task("c", &id, |t| {
                        t.attachments.push(image(&format!("{i}.png")));
                        Ok(())
                    })
                    .unwrap();
            })
        })
        .collect();
    for th in threads {
        th.join().unwrap();
    }
    let stored = CrewStore::new(&base).read_tasks("c", 10).remove(0);
    assert_eq!(
        stored.attachments.len(),
        16,
        "every concurrent change is kept"
    );
}

#[test]
fn updating_a_task_that_does_not_exist_writes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    assert!(
        store
            .update_task("c", "nope", |_| Ok(()))
            .unwrap()
            .is_none()
    );
    assert!(store.read_tasks("c", 10).is_empty());
}

fn files_named(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(prefix))
        })
        .collect()
}

// Incident (#291): a garbage `crew.json` was read as defaults, so the kill switch silently came back
// OFF and the next settings write persisted `paused: false`. An unreadable file means "unknown": stay
// paused, keep the user's bytes, and never rewrite the file from defaults.
#[test]
fn a_corrupt_crew_json_reads_as_paused_and_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    std::fs::write(store.crew_settings_path(), b"{\"paused\": tru").unwrap();

    assert!(
        store.load_crew_settings().paused,
        "a crew.json that cannot be parsed must keep the crew paused"
    );
    // A zero-length file (a crash between create and write) is just as unreadable.
    std::fs::write(store.crew_settings_path(), b"").unwrap();
    assert!(store.load_crew_settings().paused);

    // Saving settings over it would persist `paused: false` from defaults: refuse, keep the bytes.
    std::fs::write(store.crew_settings_path(), b"{\"paused\": tru").unwrap();
    let err = store
        .save_crew_settings(&CrewSettings::default())
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
    assert_eq!(
        std::fs::read(store.crew_settings_path()).unwrap(),
        b"{\"paused\": tru"
    );
}

// The only way out of a corrupt crew.json is an explicit decision: `acknowledge` moves the bytes aside
// and writes a fresh paused file, so a restart keeps the crew paused until the user resumes.
#[test]
fn a_corrupt_crew_json_is_set_aside_and_replaced_by_a_paused_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    std::fs::write(store.crew_settings_path(), b"garbage").unwrap();

    store.recover_crew_settings().unwrap();

    let aside = files_named(dir.path(), "crew.json.corrupt-");
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), b"garbage");
    let fresh: CrewSettings =
        serde_json::from_slice(&std::fs::read(store.crew_settings_path()).unwrap()).unwrap();
    assert!(fresh.paused, "the replacement must start paused");
    // Now it is a healthy file again: resuming works.
    store
        .save_crew_settings(&CrewSettings {
            paused: false,
            ..fresh
        })
        .unwrap();
    assert!(!store.load_crew_settings().paused);
}

// Incident (#291): garbage `secrets.json` loaded as `{}`, `set_secret` inserted one key and rewrote the
// file: every other secret of the crewmate was gone. It must refuse and leave the bytes alone.
#[test]
fn set_secret_on_a_corrupt_secrets_file_errors_and_keeps_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    store.set_secret("aaa", "KEEP_ME", "hunter22").unwrap();
    let path = store.secrets_path("aaa");
    // A torn write: the file cut in the middle of the second entry.
    let torn = br#"{"KEEP_ME":"hunter22","OTHER":"sec"#;
    std::fs::write(&path, torn).unwrap();

    let err = store.set_secret("aaa", "NEW", "value1234").unwrap_err();

    assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
    assert!(
        err.to_string().contains("secrets.json"),
        "the error names the file: {err}"
    );
    // Moved aside, not rewritten: the torn bytes are the user's only copy of those secrets.
    assert!(!path.exists(), "nothing was rewritten at the original path");
    let aside = files_named(&store.crewmate_dir("aaa"), "secrets.json.corrupt-");
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), torn);
    assert!(
        err.to_string().contains(&aside[0].display().to_string()),
        "the error says where the bytes are: {err}"
    );
}

// The engine must not start with an empty environment as if the secrets never existed without a trace:
// a corrupt file is set aside (recoverable by hand) and the run proceeds without them.
#[test]
fn secret_env_sets_a_corrupt_secrets_file_aside() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    let path = store.secrets_path("aaa");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"not json").unwrap();

    assert!(store.secret_env("aaa").is_empty());

    let aside = files_named(&store.crewmate_dir("aaa"), "secrets.json.corrupt-");
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), b"not json");
    assert!(
        !path.exists(),
        "the corrupt file no longer shadows a fresh one"
    );
    // After the quarantine, setting a secret works and starts a clean file.
    store.set_secret("aaa", "NEW", "value1234").unwrap();
    assert_eq!(store.secret_env("aaa").get("NEW").unwrap(), "value1234");
}

// The sign-in gate reads only the names of what the agent gets in its environment: the same names `secret_env` delivers,
// a revoked secret not among them.
#[test]
fn secret_env_names_are_the_names_secret_env_delivers() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    store
        .set_secret("aaa", "ANTHROPIC_API_KEY", "sk-ant-1234")
        .unwrap();
    store.set_secret("aaa", "OLD_TOKEN", "value1234").unwrap();
    store
        .revoke_secret(&super::secrets::Owner::Crewmate("aaa".into()), "OLD_TOKEN")
        .unwrap();
    let delivered: Vec<String> = store.secret_env("aaa").into_keys().collect();
    assert_eq!(delivered, ["ANTHROPIC_API_KEY"]);
    assert_eq!(store.secret_env_names("aaa"), delivered);
}

// A secrets file that merely does not exist is not an incident: first secret of a crewmate.
#[test]
fn a_missing_secrets_file_is_empty_and_leaves_nothing_aside() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    assert!(store.secret_env("aaa").is_empty());
    store.set_secret("aaa", "K", "value1234").unwrap();
    assert!(files_named(&store.crewmate_dir("aaa"), "secrets.json.corrupt").is_empty());
}

// Regression (#297): deleting a crewmate while its turn still ran left `tasks.jsonl` behind: the
// turn's last `append_task` recreated `crew/<id>/` without a `crewmate.json`, and every start logged
// "skipped, unreadable". Every write path must refuse once the crewmate is deleted.
#[test]
fn nothing_recreates_the_directory_of_a_deleted_crewmate() {
    let dir = tempfile::tempdir().unwrap();
    let store = CrewStore::new(dir.path());
    let crewmate: Crewmate = serde_json::from_str(&legacy_crewmate_json("gone")).unwrap();
    store.save_crewmate(&crewmate).unwrap();
    let task = Task::new("test", "p");
    store.append_task("gone", &task).unwrap();

    store.delete_crewmate_dir("gone").unwrap();
    assert!(!store.crewmate_dir("gone").exists());

    // A second store over the same files (handlers build their own) is refused too.
    let other = CrewStore::new(dir.path());
    assert!(store.append_task("gone", &task).is_err());
    assert!(other.append_task("gone", &task).is_err());
    assert!(store.append_runner_state("gone", &task).is_err());
    assert!(
        store
            .update_task("gone", &task.id, |_| Ok(()))
            .unwrap()
            .is_none()
    );
    assert!(store.save_crewmate(&crewmate).is_err());
    assert!(store.write_memory("gone", "late").is_err());
    assert!(
        store
            .save_session("gone", &CrewmateSession::default())
            .is_err()
    );
    assert!(store.set_secret("gone", "K", "value1234").is_err());
    assert!(
        !store.crewmate_dir("gone").exists(),
        "a late write recreated crew/gone/"
    );

    // Another crewmate, and another store dir, are not affected.
    let alive: Crewmate = serde_json::from_str(&legacy_crewmate_json("alive")).unwrap();
    store.save_crewmate(&alive).unwrap();
    store.append_task("alive", &Task::new("test", "p")).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    CrewStore::new(elsewhere.path())
        .append_task("gone", &task)
        .unwrap();
}

// Regression (security review of #448, B1): a crewmate that plants `memory.md -> <file>` in its own
// directory must not make hostd, which reads and writes that file for the apps as the crew user, read or
// overwrite the file behind the link (hostd.token, another crewmate's secrets).
#[cfg(unix)]
#[test]
fn hostds_memory_read_and_write_never_follow_a_link_the_crewmate_planted() {
    let t = tempfile::tempdir().unwrap();
    let setup = super::super::spawn::layout::Setup {
        socket: t.path().join("s.sock"),
        provision_socket: t.path().join("p.sock"),
        containers_socket: t.path().join("c.sock"),
        root: t.path().join("cm").to_string_lossy().into_owned(),
        hook_port: 0,
        capture_dir: std::path::PathBuf::from("/nonexistent/capture"),
        rustup_home: std::path::PathBuf::from("/nonexistent/rustup"),
    };
    let store = CrewStore::new(&t.path().join("hostd")).with_isolation(Some(setup));
    let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
    let memory = store.memory_path(id);
    std::fs::create_dir_all(memory.parent().unwrap()).unwrap();
    let secret = t.path().join("hostd.token");
    std::fs::write(&secret, "token-abc").unwrap();
    std::os::unix::fs::symlink(&secret, &memory).unwrap();

    assert_eq!(store.read_memory(id), "", "read the file behind the link");
    assert!(store.write_memory(id, "overwritten").is_err());
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "token-abc");

    // A regular file is still read and written in place.
    std::fs::remove_file(&memory).unwrap();
    std::fs::write(&memory, "").unwrap();
    store.write_memory(id, "likes tabs").unwrap();
    assert_eq!(store.read_memory(id), "likes tabs");
}

fn session(id: &str) -> CrewmateSession {
    CrewmateSession {
        session_id: Some(id.into()),
        session_file: None,
        created_at: 1,
        fork: false,
    }
}

// Two tasks of one crewmate never share an engine session: each has its own file, and saving one leaves the other as it was.
#[test]
fn each_task_keeps_its_own_engine_session() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    store
        .save_task_session("c1", "t-a", &session("sess-a"))
        .unwrap();
    store
        .save_task_session("c1", "t-b", &session("sess-b"))
        .unwrap();
    store
        .save_task_session("c1", "t-a", &session("sess-a2"))
        .unwrap();
    assert_eq!(
        store
            .load_task_session("c1", "t-a", false)
            .session_id
            .as_deref(),
        Some("sess-a2")
    );
    assert_eq!(
        store
            .load_task_session("c1", "t-b", false)
            .session_id
            .as_deref(),
        Some("sess-b")
    );
    // A task that never ran has none.
    assert_eq!(
        store.load_task_session("c1", "t-new", false).session_id,
        None
    );
}

// A crewmate's `session.json` from before sessions were per task: a task that was already running when hostd was updated
// (`inherit_legacy`) continues it, a new task never does, and once the task saved its own that one wins.
#[test]
fn the_old_crewmate_session_is_inherited_only_by_a_task_that_began_before_and_only_until_it_saves_its_own()
 {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    store.save_session("c1", &session("old")).unwrap();
    assert_eq!(store.load_task_session("c1", "t1", false).session_id, None);
    assert_eq!(
        store
            .load_task_session("c1", "t1", true)
            .session_id
            .as_deref(),
        Some("old")
    );
    store
        .save_task_session("c1", "t1", &session("new"))
        .unwrap();
    assert_eq!(
        store
            .load_task_session("c1", "t1", true)
            .session_id
            .as_deref(),
        Some("new")
    );
    assert_eq!(
        store.load_session("c1").session_id.as_deref(),
        Some("old"),
        "the old file is left as it was"
    );
}

// A task id is a file name hostd made; anything with a path in it is refused, never joined.
#[test]
fn a_task_id_that_is_a_path_has_no_session_file() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    for bad in ["../x", "a/b", "", "a.json", &"x".repeat(65)] {
        assert!(
            store.save_task_session("c1", bad, &session("s")).is_err(),
            "{bad:?}"
        );
        assert_eq!(store.load_task_session("c1", bad, false).session_id, None);
    }
    assert!(!t.path().join("crew/x.json").exists());
}

#[test]
fn a_session_is_held_by_another_task_when_that_tasks_file_names_it() {
    let t = tempfile::tempdir().unwrap();
    let store = CrewStore::new(t.path());
    store.save_task_session("c1", "t1", &session("s1")).unwrap();
    store.save_task_session("c1", "t2", &session("s2")).unwrap();
    assert!(store.session_stored_by_other("c1", "t2", "s1"));
    assert!(
        !store.session_stored_by_other("c1", "t1", "s1"),
        "its own is not another's"
    );
    assert!(!store.session_stored_by_other("c1", "t1", "nobody"));
    store.save_session("c1", &session("legacy")).unwrap();
    assert!(store.session_stored_by_other("c1", "t1", "legacy"));
}

// Regression: two equal keys in `ask_user` broke the card, and an answer by key could mean either.
#[test]
fn ask_options_have_one_key_each_and_lose_no_choice() {
    let option = |key: &str, title: &str| AskOption {
        key: key.into(),
        title: title.into(),
        subtitle: None,
    };
    let got = unique_options(vec![
        option("a", "Yes"),
        option("a", "Yes"),
        option("a", "Later"),
        option("a-2", "Maybe"),
    ]);
    let got: Vec<_> = got
        .iter()
        .map(|o| (o.key.as_str(), o.title.as_str()))
        .collect();
    assert_eq!(got, [("a", "Yes"), ("a-2", "Later"), ("a-2-2", "Maybe")]);
}
