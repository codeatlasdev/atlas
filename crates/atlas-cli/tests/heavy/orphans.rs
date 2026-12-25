//! A queued job leaves with the process that submitted it; one that started does not.

use super::*;

/// A shell that runs `line` as its foreground job, with the signals a terminal session has.
fn submitter(dir: &Path, line: &str) -> Kid {
    let mut c = Command::new("sh");
    c.args(["-c", line]);
    for (k, v) in heavy(dir, 1).get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: only async-signal-safe calls between fork and exec. The test runner may ignore these two, and an
    // ignored signal is exactly how `nohup` and a background job say they outlive their shell.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
            libc_signal(1, 0);
            libc_signal(2, 0);
            Ok(())
        });
    }
    Kid(c.spawn().unwrap())
}

// A runner that kills its child leaves the child's `atlas run` queued for nobody.
#[test]
fn a_queued_job_leaves_when_the_process_that_submitted_it_is_gone_unless_it_was_set_to_outlive_it()
{
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release-front");
    let _front = Kid(
        run(&f.dir, 1, "front", &held_script(&f.log, "front", &release))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for("front to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["front"]).then_some(())
    });
    let ran = f.dir.parent().unwrap().join("ran");
    let job = |label: &str| {
        format!(
            "{BIN} run --heavy --label {label} -- 'echo {label} >> {}'",
            ran.display()
        )
    };
    let abandoned = submitter(&f.dir, &format!("{}; true", job("abandoned")));
    let mut nohup = submitter(
        &f.dir,
        &format!("nohup {} >/dev/null 2>&1 & true", job("nohup")),
    );
    let mut background = submitter(&f.dir, &format!("{} & true", job("background")));
    nohup.wait().unwrap();
    background.wait().unwrap();
    wait_for("three to queue", HANG, || {
        (labels(&status(&f.dir, 1)["queued"]).len() == 3).then_some(())
    });
    drop(abandoned);
    wait_for("the abandoned job to leave", HANG, || {
        let queued = labels(&status(&f.dir, 1)["queued"]);
        (!queued.contains(&"abandoned".to_string())).then_some(())
    });
    let mut queued = labels(&status(&f.dir, 1)["queued"]);
    queued.sort();
    assert_eq!(queued, ["background", "nohup"]);
    std::fs::write(&release, b"").unwrap();
    wait_for("both kept jobs to run", HANG, || {
        let text = std::fs::read_to_string(&ran).unwrap_or_default();
        (text.lines().count() == 2).then_some(())
    });
}

#[test]
fn a_job_that_started_runs_to_its_end_whatever_becomes_of_its_submitter() {
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release");
    let done = f.dir.parent().unwrap().join("done");
    let script = format!(
        "while [ ! -e {r} ] && [ -d {d} ]; do sleep 0.05; done; touch {m}",
        r = release.display(),
        d = f.dir.display(),
        m = done.display()
    );
    let shell = submitter(
        &f.dir,
        &format!("{BIN} run --heavy --label started -- '{script}'; true"),
    );
    wait_for("the job to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["started"]).then_some(())
    });
    drop(shell);
    // Longer than a queued job takes to notice.
    std::thread::sleep(Duration::from_secs(2));
    std::fs::write(&release, b"").unwrap();
    wait_for("the job to finish", HANG, || done.exists().then_some(()));
}
