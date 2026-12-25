use super::*;
use std::fs::{self, File, FileTimes};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const NOW: u64 = 1_800_000_000;
const HOUR: u64 = 3600;

/// A file of `bytes` last written and read `age` seconds before [`NOW`].
fn file(path: &Path, bytes: usize, age: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![0u8; bytes]).unwrap();
    let at: SystemTime = UNIX_EPOCH + Duration::from_secs(NOW - age);
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(at).set_accessed(at))
        .unwrap();
}

fn caches(home: &Path) -> Vec<Cache> {
    table(&|_| None, home, Os::Mac)
}

fn proc(name: &str, command: &str) -> Running {
    Running {
        name: name.into(),
        command: command.into(),
    }
}

fn report<'a>(all: &'a [CacheReport], id: &str) -> &'a CacheReport {
    all.iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no {id} in {all:?}"))
}

#[test]
fn a_file_used_an_hour_ago_stays_at_any_pressure_and_one_unused_for_the_kept_days_goes() {
    let home = tempfile::tempdir().unwrap();
    let go = home.path().join("Library/Caches/go-build");
    file(&go.join("ab/hot-d"), 10, HOUR);
    file(&go.join("ab/week-d"), 200, 7 * DAY);
    file(&go.join("cd/old-d"), 3000, 30 * DAY);
    let at = |free: u8| {
        let all = survey(&caches(home.path()), &[], NOW, &|_| Some(free));
        let r = report(&all, "go-build");
        let c = r.candidates.clone().unwrap();
        (r.bytes.unwrap(), c.entries, c.bytes, r.keep_days)
    };
    assert_eq!(at(60), (3210, 1, 3000, 14));
    assert_eq!(at(3), (3210, 2, 3200, 2), "a full disk keeps fewer days");
    let hot = Entry {
        path: go.join("ab/hot-d"),
        bytes: 10,
        used: Some(NOW - HOUR),
    };
    assert!(!stale(&hot, NOW, 0), "the last day stays whatever is asked");
    assert!(
        !stale(&Entry { used: None, ..hot }, NOW, 2),
        "an unknown age is kept"
    );
}

#[test]
fn a_folder_entry_is_as_recent_as_its_newest_file() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("Library/Developer/Xcode/DerivedData");
    file(&data.join("App-abc/info.plist"), 1, 40 * DAY);
    file(&data.join("App-abc/Build/product"), 1, HOUR);
    file(&data.join("Old-def/info.plist"), 7, 40 * DAY);
    // Folders keep the time of their last change, which is now.
    let all = survey(&caches(home.path()), &[], NOW, &|_| Some(50));
    let c = report(&all, "xcode-derived-data")
        .candidates
        .clone()
        .unwrap();
    assert_eq!((c.entries, c.bytes), (1, 7));
}

#[test]
fn a_running_tool_protects_its_own_cache_and_no_other() {
    let home = tempfile::tempdir().unwrap();
    file(
        &home.path().join("Library/Caches/go-build/ab/x-d"),
        5,
        30 * DAY,
    );
    file(
        &home.path().join(".npm/_cacache/content-v2/aa/bb"),
        9,
        30 * DAY,
    );
    let at = |procs: &[Running]| {
        let all = survey(&caches(home.path()), procs, NOW, &|_| Some(50));
        ["go-build", "npm"].map(|id| {
            let r = report(&all, id);
            (r.in_use.clone(), r.candidates.clone().unwrap().bytes)
        })
    };
    assert_eq!(at(&[proc("cargo", "cargo build")]), [(None, 5), (None, 9)]);
    assert_eq!(
        at(&[proc("go", "/usr/local/go/bin/go build ./...")]),
        [(Some("go".into()), 0), (None, 9)]
    );
    assert_eq!(
        at(&[proc(
            "node",
            "node /opt/lib/node_modules/npm/bin/npm-cli.js ci"
        )]),
        [(None, 5), (Some("npm-cli.js".into()), 0)]
    );
    // A node that is not npm says nothing about npm's cache.
    assert_eq!(
        at(&[proc("node", "node server.js")]),
        [(None, 5), (None, 9)]
    );
}

// A word that only happens to be a tool's name is not that tool running.
#[test]
fn a_tool_name_among_another_programs_arguments_protects_nothing() {
    let home = tempfile::tempdir().unwrap();
    file(&home.path().join(".cache/uv/archive-v0/x"), 5, 30 * DAY);
    let uv = caches(home.path())
        .into_iter()
        .find(|c| c.id == "uv")
        .unwrap();
    for p in [proc("vim", "vim uv"), proc("git", "git log --grep uv")] {
        assert_eq!(in_use(&uv, std::slice::from_ref(&p)), None, "{p:?}");
    }
    assert_eq!(
        in_use(&uv, &[proc("python3", "python3 -m uv sync")]),
        Some("uv".into())
    );
}

// Linux records reads (relatime); macOS and Windows leave the access time alone, so there the age is the last write.
#[test]
fn a_report_says_whether_an_age_counts_reads_or_only_writes() {
    let home = tempfile::tempdir().unwrap();
    for dir in [
        "Library/Caches/go-build/ab/x-d",
        ".npm/_cacache/content-v2/aa/bb",
        ".cache/go-build/ab/x-d",
    ] {
        file(&home.path().join(dir), 1, DAY);
    }
    let age_by = |os: Os, id: &str| {
        let all = survey(&table(&|_| None, home.path(), os), &[], NOW, &|_| Some(50));
        serde_json::to_value(report(&all, id)).unwrap()["age_by"].clone()
    };
    assert_eq!(age_by(Os::Mac, "go-build"), "use");
    assert_eq!(age_by(Os::Mac, "npm"), "write");
    assert_eq!(age_by(Os::Linux, "npm"), "use");
}

#[cfg(unix)]
#[test]
fn an_entry_with_a_folder_that_cannot_be_read_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let entry = home.path().join(".gradle/caches/modules-2/files-2.1/group");
    file(&entry.join("locked/jar"), 5, 90 * DAY);
    let locked = entry.join("locked");
    File::open(&locked)
        .unwrap()
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH))
        .unwrap();
    File::open(&entry)
        .unwrap()
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH))
        .unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let all = survey(&caches(home.path()), &[], NOW, &|_| Some(50));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        report(&all, "gradle").candidates.clone().unwrap().entries,
        0
    );
}

#[test]
fn docker_build_cache_is_trimmed_by_age_and_volumes_are_no_part_of_it() {
    let r = docker(&[], 14);
    assert_eq!(
        r.trim.as_deref(),
        Some("docker builder prune --filter until=336h")
    );
    assert!(!r.trim.unwrap().contains("volume"));
    assert_eq!(
        docker(&[], 0).trim.as_deref(),
        Some("docker builder prune --filter until=24h")
    );
    let building = docker(&[proc("docker", "docker compose build api")], 14);
    assert_eq!(building.in_use.as_deref(), Some("docker build"));
    assert_eq!(docker(&[proc("docker", "docker ps")], 14).in_use, None);
}

#[test]
fn bun_install_cache_is_never_a_candidate() {
    let home = tempfile::tempdir().unwrap();
    let bun = home.path().join(".bun/install/cache");
    file(&bun.join("pkg/index.js"), 100, 90 * DAY);
    let inside = bun.join("go").to_string_lossy().into_owned();
    // Also when a variable points another tool's cache into it, or around it.
    for gocache in [
        None,
        Some(inside),
        Some(home.path().join(".bun").to_string_lossy().into_owned()),
    ] {
        let env = |name: &str| (name == "GOCACHE").then(|| gocache.clone()).flatten();
        for cache in table(&env, home.path(), Os::Mac) {
            for root in &cache.roots {
                assert!(
                    !root.starts_with(&bun) && !bun.starts_with(root),
                    "{}: {root:?}",
                    cache.id
                );
            }
        }
    }
}

#[test]
fn trimmed_bytes_that_come_back_within_a_day_are_regret() {
    let t = |name: &str, bytes| Trimmed {
        path: PathBuf::from(name),
        bytes,
        at: NOW,
    };
    let trimmed = [
        t("soon", 1),
        t("late", 10),
        t("gone", 100),
        t("untouched", 1000),
    ];
    let written = |p: &Path| match p.to_str().unwrap() {
        "soon" => Some(NOW + HOUR),
        "late" => Some(NOW + 2 * DAY),
        "untouched" => Some(NOW - DAY),
        _ => None,
    };
    assert_eq!(regret(&trimmed, &written), 1);
}

#[test]
fn a_launch_agent_and_a_systemd_timer_that_delete_a_known_cache_are_named() {
    let plist = r#"<plist version="1.0"><dict>
  <key>Label</key><string>dev.someone.disk-guard</string>
  <key>ProgramArguments</key><array><string>/bin/sh</string><string>/Users/x/.local/bin/disk-guard</string></array>
  <key>StartInterval</key><integer>1800</integer>
</dict></plist>"#;
    let script = "#!/bin/sh\n# keeps ~/.gradle/caches\nrm -rf \"$HOME/Library/Caches/go-build\"\n";
    let read = |p: &str| (p == "/Users/x/.local/bin/disk-guard").then(|| script.to_string());
    let guard = launch_agent("/Users/x/Library/LaunchAgents/g.plist", plist, &read).unwrap();
    let timer = systemd_timer(
        "/home/x/.config/systemd/user/prune.timer",
        "[Service]\nType=oneshot\nExecStart=-/usr/bin/docker system prune -af\n",
        &read,
    );
    let harmless = systemd_timer(
        "/h/backup.timer",
        "ExecStart=/usr/bin/rsync -a ~/.npm /backup\n",
        &read,
    );
    let found = cleaners(&[guard, timer, harmless]);
    let got: Vec<(&str, &[&str])> = found
        .iter()
        .map(|c| (c.name.as_str(), c.caches.as_slice()))
        .collect();
    assert_eq!(
        got,
        [
            ("dev.someone.disk-guard", &["go-build"][..]),
            ("prune", &["docker-build-cache"][..]),
        ]
    );
    // No schedule, no scheduled cleaner.
    assert!(
        launch_agent(
            "a.plist",
            &plist.replace("StartInterval", "RunAtLoad"),
            &read
        )
        .is_none()
    );
    let cron = crontab(
        "SHELL=/bin/sh\n# nightly\n0 3 * * * rm -rf ~/.cache/uv\n@daily true\n",
        &read,
    );
    assert_eq!(cleaners(&cron)[0].caches, ["uv"]);
}
