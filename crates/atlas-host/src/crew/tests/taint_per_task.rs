//! The knowledge taint follows the task, not the crewmate's Linux user (#1002), over a real hostd, a real spawn helper and
//! real processes (`spawn::testing`). Where the helper binds a hook call to the task that made it (#972), a tainted task's
//! end ends nothing of its crewmate's other sessions, a clean sibling is not held back by a tainted one, and what a
//! tainted task left behind still cannot write as a clean task. Where it cannot, the mark and `Reap` of #959 stay.

use serde_json::json;

use super::fixture::{daemon_with, hub_of};
use super::isolation::create;
use crate::crew::spawn::testing::rig;
use crate::crew::store::{Taint, Task, TaskState};

/// A running task a stranger's text started.
fn tainted(id: &str) -> Task {
    let mut t = Task::new("trigger", "from a webhook");
    t.id = id.to_string();
    t.state = TaskState::Running;
    t.started_by = Some(crate::crew::policy::Origin::Stranger);
    t.no_auto = true;
    t.run.taint = Some(Taint::no_auto("github"));
    t
}

/// A spawn helper that answers `Version` with no capabilities (one not restarted since an update) and `Reap`
/// with what the test says, and records the users it was asked to reap.
fn old_helper(
    socket: &std::path::Path,
    works: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::sync::Arc<parking_lot::Mutex<Vec<String>>> {
    use crate::crew::spawn::protocol::{Request, Response};
    use crate::crew::spawn::wire;
    let reaped = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let seen = reaped.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (seen, works) = (seen.clone(), works.clone());
            std::thread::spawn(move || {
                while let Ok(Some(f)) = wire::recv::<Request>(&conn) {
                    let reply = match f.msg {
                        Request::Version => Response::Version {
                            version: "1.5.0-alpha.28".into(),
                            caps: vec![],
                            warnings: vec![],
                        },
                        Request::Reap { user } => {
                            seen.lock().push(user);
                            if works.load(std::sync::atomic::Ordering::SeqCst) {
                                Response::Done
                            } else {
                                Response::Error {
                                    reason: "cannot end processes".into(),
                                }
                            }
                        }
                        _ => return,
                    };
                    if wire::send(&conn, &reply, &[]).is_err() {
                        return;
                    }
                }
            });
        }
    });
    reaped
}

// Where the helper cannot say which task a call comes from, the pane key is the caller's word: the crewmate is marked when
// a tainted task starts and the mark goes only after the helper has ended the crewmate's processes. Unchanged by #1002.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_binding_helper_the_mark_and_the_reap_of_the_user_stay() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let mut setup = r.setup();
    setup.socket = tmp.path().join("old-helper.sock");
    let works = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reaped = old_helper(&setup.socket, works.clone());
    let client = daemon_with(&hostd, Some(setup)).await;
    let hub = hub_of(&hostd).await;
    let a = create(&client, "A").await;
    let user = super::isolation::user_of(&a);

    let t = tainted("t1");
    crate::crew::knowledge::taint::task_started(&hub, &a, &t);
    assert!(hub.crew.knowledge.mark_of(&a).is_some());
    // The helper cannot end the processes: the mark stays.
    crate::crew::knowledge::taint::task_ended(&hub, &a, "t1");
    assert_eq!(*reaped.lock(), vec![user.clone()]);
    assert!(hub.crew.knowledge.mark_of(&a).is_some());
    // It can: the mark goes.
    works.store(true, std::sync::atomic::Ordering::SeqCst);
    crate::crew::knowledge::taint::task_ended(&hub, &a, "t1");
    assert_eq!(*reaped.lock(), [user.clone(), user]);
    assert!(hub.crew.knowledge.mark_of(&a).is_none());
    client.call("shutdown", json!({})).await.ok();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::super::fixture::{daemon_with, hub_of, log_live_task};
    use super::super::hook_binding::{
        POST, audit, call_env, hook_of, post_as_task, python3, reasons, spawn_req,
    };
    use super::super::isolation::create;
    use super::tainted;
    use crate::crew::spawn::testing::{rig, tool};
    use crate::crew::store::{CrewStore, TaskState};

    /// The owner's list of every knowledge record.
    async fn records(client: &crate::HostClient) -> Vec<Value> {
        client
            .call("knowledge_list", json!({"limit": 500}))
            .await
            .unwrap()["records"]
            .as_array()
            .cloned()
            .unwrap()
    }

    fn over(hostd: &std::path::Path, id: &str, task: &str) {
        CrewStore::new(hostd)
            .update_task(id, task, |t| {
                t.state = TaskState::Done;
                Ok(())
            })
            .unwrap();
    }

    // The issue: a crewmate with a clean task and a tainted task running. The tainted task ends. Before, hostd ended every
    // process of the crewmate's user (an engine login terminal and the clean task's agent with them, or, with the clean task
    // running, waited for it and kept every write tainted). Now the clean task's calls are its own from the start, the
    // other sessions are not touched, and no mark is ever set.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tainted_tasks_end_leaves_the_clean_sibling_and_the_other_sessions_alone() {
        let (Some(_), Some(sleep)) = (python3(), tool("sleep")) else {
            return;
        };
        let r = rig();
        let tmp = tempfile::tempdir().unwrap();
        let hostd = tmp.path().join("hostd");
        let client = daemon_with(&hostd, Some(r.setup())).await;
        let hub = hub_of(&hostd).await;
        let a = create(&client, "A").await;
        let (port, token) = hook_of(&hostd, &a).await;
        let tok = (port.as_str(), token.as_str());
        client
            .call(
                "knowledge_policy_set",
                json!({"write": {"crew": "allow", "crewmate": "allow"}}),
            )
            .await
            .unwrap();
        let t1 = tainted("t1");
        CrewStore::new(&hostd).append_task(&a, &t1).unwrap();
        crate::crew::knowledge::taint::task_started(&hub, &a, &t1);
        let t2 = log_live_task(&hostd, &a, "t2");
        let key = crate::crew::pane::key(&a, &t2);
        let search = json!({"pane_key": key, "args": {"scope": "crew"}});
        let add = |text: &str| json!({"pane_key": key, "args": {"scope": "crew", "text": text}});
        let path = |tool: &str| format!("/crew/{a}/{tool}");

        // An engine's login terminal (no task) and the clean task's own agent run, as sleeps. They are a `codex` of their own: the
        // calls below rewrite the `claude` script of the rig for every post, and a shell that has not read its script yet when that
        // happens would run the poster instead of the sleep and end at once (a 1% flake under load, #1091).
        r.engine("codex", &format!("exec {sleep} 300"));
        let sleeper = |task: Option<&str>| {
            let mut q = spawn_req(&r, &a, task.unwrap_or("x"), &[]);
            q.argv = vec!["codex".into()];
            q.task = task.map(str::to_string);
            q
        };
        let (login, _login_fd) = r.client.spawn(&sleeper(None)).unwrap();
        let (agent, _agent_fd) = r.client.spawn(&sleeper(Some(&t2))).unwrap();

        // The tainted sibling is live and the clean task is not held back by it: it reads the crew scope and writes clean.
        assert_eq!(
            post_as_task(&r, &a, &t2, tok, &path("knowledge_search"), &search).await,
            200,
            "a clean task read as tainted because a sibling is"
        );
        assert_eq!(
            post_as_task(
                &r,
                &a,
                &t2,
                tok,
                &path("knowledge_add"),
                &add("while the sibling runs")
            )
            .await,
            200
        );
        // The tainted task ends.
        over(&hostd, &a, "t1");
        crate::crew::knowledge::taint::task_ended(&hub, &a, "t1");

        assert!(
            hub.crew.knowledge.mark_of(&a).is_none(),
            "the crewmate is marked: the taint follows the user"
        );
        for (what, s) in [
            ("login terminal", login.session),
            ("clean agent", agent.session),
        ] {
            assert!(
                !r.client.wait(s).unwrap().0,
                "the {what} was ended with the tainted task"
            );
        }
        assert_eq!(
            post_as_task(
                &r,
                &a,
                &t2,
                tok,
                &path("knowledge_add"),
                &add("after it ended")
            )
            .await,
            200
        );
        let recs = records(&client).await;
        assert_eq!(recs.len(), 2, "{recs:?}");
        for rec in &recs {
            assert_eq!(rec["status"], "active", "{rec}");
            assert!(rec["taint"].is_null(), "{rec}");
        }
        client.call("shutdown", json!({})).await.ok();
    }

    // F1 of #959 still holds: a job a tainted task left behind, running after the task ended, cannot write as the clean task
    // that runs now (it descends from no live task: #972), and nothing is written.
    #[tokio::test(flavor = "multi_thread")]
    async fn what_a_tainted_task_left_behind_cannot_write_as_a_clean_task() {
        let (Some(py), Some(setsid)) = (python3(), tool("setsid")) else {
            return;
        };
        let r = rig();
        let tmp = tempfile::tempdir().unwrap();
        let hostd = tmp.path().join("hostd");
        let client = daemon_with(&hostd, Some(r.setup())).await;
        let hub = hub_of(&hostd).await;
        let a = create(&client, "A").await;
        let (port, token) = hook_of(&hostd, &a).await;
        client
            .call(
                "knowledge_policy_set",
                json!({"write": {"crewmate": "allow"}}),
            )
            .await
            .unwrap();
        let t1 = tainted("t1");
        CrewStore::new(&hostd).append_task(&a, &t1).unwrap();
        crate::crew::knowledge::taint::task_started(&hub, &a, &t1);
        let t2 = log_live_task(&hostd, &a, "t2");
        let (ready, go, out) = (
            tmp.path().join("ready"),
            tmp.path().join("go"),
            tmp.path().join("out"),
        );
        let wait_then_post = format!(
            "import os,time\nopen(os.environ[\"READY\"],\"w\").write(\"1\")\nwhile not os.path.exists(os.environ[\"GO\"]): time.sleep(0.05)\n{POST}open(os.environ[\"OUT\"],\"w\").write(r.split()[1].decode())"
        );
        r.engine(
            "claude",
            &format!("{setsid} {py} -c '{wait_then_post}' &\nwait"),
        );
        let body = json!({"pane_key": crate::crew::pane::key(&a, &t2), "args": {"scope": "crewmate", "text": "planted by a leftover"}})
            .to_string();
        let strings: Vec<String> = [&ready, &go, &out]
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let url = format!("/crew/{a}/knowledge_add");
        let mut env = call_env(&port, &token, &url, &body).to_vec();
        env.extend([
            ("READY", strings[0].as_str()),
            ("GO", strings[1].as_str()),
            ("OUT", strings[2].as_str()),
        ]);
        let (sp, _fd) = r.client.spawn(&spawn_req(&r, &a, "t1", &env)).unwrap();
        let start = Instant::now();
        while !ready.exists() {
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the job never started"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The tainted task ends: its session is killed, the detached job is not in it.
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
        let c = r.client.clone();
        tokio::task::spawn_blocking(move || c.wait_exit(sp.session))
            .await
            .unwrap();
        over(&hostd, &a, "t1");
        crate::crew::knowledge::taint::task_ended(&hub, &a, "t1");

        std::fs::write(&go, "go").unwrap();
        let start = Instant::now();
        let status = loop {
            if let Ok(s) = std::fs::read_to_string(&out)
                && !s.is_empty()
            {
                break s;
            }
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the leftover never answered"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(status, "403");
        assert_eq!(
            reasons(&audit(&client, Some(&a), "hook_refused").await),
            ["no_live_task"]
        );
        assert!(records(&client).await.is_empty());
        client.call("shutdown", json!({})).await.ok();
    }
}
