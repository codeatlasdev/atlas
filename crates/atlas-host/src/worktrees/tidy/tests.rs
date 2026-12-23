use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn entry(id: &str, root: &Path, parent: Option<&str>, offset: u16) -> Entry {
    Entry {
        id: id.into(),
        root: root.to_string_lossy().into_owned(),
        pinned: false,
        added: "2026-01-01T00:00:00Z".into(),
        parent: parent.map(str::to_string),
        port_offset: offset,
        branch: None,
        host: None,
        identity: None,
        project: false,
    }
}

struct Sandbox {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    registry: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = atlas_core::paths::canonical(tmp.path()).unwrap();
        let registry = dir.join("desktop/projects.json");
        Sandbox {
            _tmp: tmp,
            dir,
            registry,
        }
    }

    /// A repository with one commit and a `demo/` subfolder that has its own `atlas.yaml`.
    fn repo(&self, name: &str) -> PathBuf {
        let repo = self.dir.join(name);
        std::fs::create_dir_all(repo.join("demo")).unwrap();
        std::fs::write(repo.join("demo/atlas.yaml"), "name: demo\n").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "one"]);
        repo
    }

    fn worktree(&self, repo: &Path, name: &str) -> PathBuf {
        let wt = self.dir.join("trees").join(name);
        git(
            repo,
            &["worktree", "add", "-q", "--detach", &wt.to_string_lossy()],
        );
        wt
    }

    fn save(&self, entries: &[Entry]) {
        edit_at(&self.registry, |all| {
            *all = entries.to_vec();
            Ok(())
        })
        .unwrap();
    }

    fn load(&self) -> Vec<Entry> {
        load_at(&self.registry).unwrap()
    }

    fn tidy(&self, opts: Options) -> Report {
        let lists = gather_local(&self.load());
        run(&self.registry, &lists, &opts).unwrap()
    }
}

fn apply() -> Options {
    Options {
        apply: true,
        ..Options::default()
    }
}

fn ids(rows: &[Item]) -> Vec<&str> {
    let mut v: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    v.sort_unstable();
    v
}

/// The registry of the incident (#1437), sanitised: 488 entries, 474 of them linked worktrees, 454 of
/// those gone, 3 gone projects, and 453 worktrees hanging under a subfolder project whose repository
/// root is not registered.
fn incident(b: &Sandbox) -> Vec<Entry> {
    let a = b.repo("repo-a");
    let other = b.repo("repo-b");
    let mut all = vec![
        entry("demo", &a.join("demo"), None, 0),
        entry("repo-b", &other, None, 0),
    ];
    for i in 0..9 {
        let p = b.dir.join(format!("plain-{i}"));
        std::fs::create_dir_all(&p).unwrap();
        all.push(entry(&format!("plain-{i}"), &p, None, 0));
    }
    for i in 0..3 {
        let p = b.dir.join(format!("deleted-{i}"));
        all.push(entry(&format!("deleted-{i}"), &p, None, 0));
    }
    for i in 0..453u16 {
        let root = if i < 2 {
            b.worktree(&a, &format!("a-live-{i}"))
        } else {
            b.dir.join(format!("trees/a-gone-{i}"))
        };
        let id = if i < 2 { "a-live" } else { "a-gone" };
        let offset = if i < 99 { (i + 1) * 100 } else { 0 };
        all.push(entry(&format!("{id}-{i}"), &root, Some("demo"), offset));
    }
    for i in 0..21u16 {
        let (id, root) = if i < 18 {
            ("b-live", b.worktree(&other, &format!("b-live-{i}")))
        } else {
            ("b-gone", b.dir.join(format!("trees/b-gone-{i}")))
        };
        all.push(entry(
            &format!("{id}-{i}"),
            &root,
            Some("repo-b"),
            (i + 1) * 100,
        ));
    }
    b.save(&all);
    all
}

#[test]
fn the_incident_registry_reconciles_to_its_live_entries() {
    let b = Sandbox::new();
    let before = incident(&b);
    assert_eq!(before.len(), 488);
    let dry = b.tidy(Options::default());
    assert_eq!(dry.removed.len(), 454);
    assert_eq!(b.load().len(), 488, "a dry run writes nothing");

    let done = b.tidy(apply());
    assert_eq!(done.removed.len(), 454);
    let after = b.load();
    // 488 - 454 gone worktrees + the repository root of the subfolder project.
    assert_eq!(after.len(), 35);
    let root = after
        .iter()
        .find(|e| e.root == b.dir.join("repo-a").to_string_lossy())
        .expect("the repository root is registered");
    assert_eq!(root.parent, None);
    assert_eq!(done.added.len(), 1);
    assert_eq!(ids(&done.moved), ["a-live-0", "a-live-1"]);
    for e in after.iter().filter(|e| e.id.starts_with("a-live")) {
        assert_eq!(e.parent.as_deref(), Some(root.id.as_str()));
    }
    // The 3 gone projects stay: nothing proves they will not come back, the user removes them.
    assert_eq!(
        after.iter().filter(|e| e.id.starts_with("deleted")).count(),
        3
    );
    // Offsets of the gone worktrees are free again.
    assert_eq!(super::super::naming::free_offset(&after, &root.id), 300);
}

#[test]
fn undo_restores_entries_parents_and_offsets_and_stays_undone_on_the_next_automatic_run() {
    let b = Sandbox::new();
    let before = incident(&b);
    b.tidy(apply());
    let back = undo(&b.registry, None).unwrap();
    assert_eq!(back.removed.len(), 454);
    let after = b.load();
    let key = |e: &Entry| (e.id.clone(), e.parent.clone(), e.port_offset);
    let mut got: Vec<_> = after.iter().map(key).collect();
    let mut want: Vec<_> = before.iter().map(key).collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);

    let auto = b.tidy(Options {
        apply: true,
        auto: true,
        ..Options::default()
    });
    assert!(auto.removed.is_empty() && auto.moved.is_empty());
    // The person asking again (Refresh) does it again.
    assert_eq!(b.tidy(apply()).removed.len(), 454);
}

#[test]
fn a_locked_worktree_and_one_git_still_lists_stay() {
    let b = Sandbox::new();
    let repo = b.repo("r");
    let locked = b.worktree(&repo, "locked");
    git(&repo, &["worktree", "lock", &locked.to_string_lossy()]);
    std::fs::remove_dir_all(&locked).unwrap();
    b.save(&[
        entry("r", &repo, None, 0),
        entry("locked", &locked, Some("r"), 100),
    ]);
    let done = b.tidy(apply());
    assert!(done.removed.is_empty());
    assert_eq!(ids(&done.kept), ["locked"]);
}

#[test]
fn an_unmounted_volume_keeps_its_worktrees_even_when_git_calls_them_prunable() {
    let b = Sandbox::new();
    let repo = b.repo("r");
    let volumes = b.dir.join("Volumes");
    let wt = volumes.join("disk/wt");
    git(
        &repo,
        &["worktree", "add", "-q", "--detach", &wt.to_string_lossy()],
    );
    b.save(&[
        entry("r", &repo, None, 0),
        entry("wt", &wt, Some("r"), 100),
        entry("disk-project", &volumes.join("disk/p"), None, 0),
    ]);
    std::fs::remove_dir_all(volumes.join("disk")).unwrap();
    let done = b.tidy(Options {
        apply: true,
        projects: true,
        removable: vec![volumes],
        ..Options::default()
    });
    assert!(done.removed.is_empty(), "{:?}", done.removed);
    assert_eq!(ids(&done.kept), ["disk-project", "wt"]);
}

#[test]
fn an_offline_host_keeps_its_worktrees_and_a_reachable_one_proves_them() {
    let b = Sandbox::new();
    let mut r = entry("r", Path::new("/srv/r"), None, 0);
    let mut wt = entry("wt", Path::new("/srv/wt"), Some("r"), 100);
    r.host = Some("ssh:box".into());
    wt.host = r.host.clone();
    b.save(&[r, wt]);
    let offline = run(&b.registry, &HashMap::new(), &apply()).unwrap();
    assert!(offline.removed.is_empty());
    let lists = HashMap::from([("r".to_string(), "worktree /srv/r\n".to_string())]);
    let online = run(&b.registry, &lists, &apply()).unwrap();
    assert_eq!(ids(&online.removed), ["wt"]);
}

/// `take_missing` dropped every child of a gone parent, live ones included, and counted any folder it
/// could not read as gone.
#[test]
fn remove_all_never_takes_a_live_worktree_and_keeps_the_parent_it_hangs_from() {
    let b = Sandbox::new();
    let repo = b.repo("r");
    let live = b.worktree(&repo, "live");
    let gone = b.dir.join("trees/gone");
    b.save(&[
        entry("sub", &repo.join("moved-away"), None, 0),
        entry("live", &live, Some("sub"), 100),
        entry("gone", &gone, Some("sub"), 200),
        entry("main", &b.dir.join("main-moved"), None, 0),
        entry("orphan", &b.worktree(&repo, "orphan"), Some("main"), 100),
    ]);
    // The main checkout moved away: its worktrees cannot reach the repository any more.
    let orphan = b.dir.join("trees/orphan");
    std::fs::write(orphan.join(".git"), "gitdir: /nowhere\n").unwrap();
    let done = b.tidy(Options {
        apply: true,
        projects: true,
        ..Options::default()
    });
    let left = b.load();
    let has = |id: &str| left.iter().any(|e| e.id == id);
    assert!(has("live") && has("orphan"), "{left:?}");
    assert!(has("main"), "the parent of a live worktree stays");
    assert!(!has("gone"));
    // `live` reached its repository itself: it moved to the root, so nothing holds `sub` back.
    assert!(!has("sub"));
    let live = left.iter().find(|e| e.id == "live").unwrap();
    let parent = live.parent.clone().unwrap();
    assert_eq!(
        left.iter().find(|e| e.id == parent).unwrap().root,
        repo.to_string_lossy()
    );
    assert!(done.kept.iter().any(|k| k.id == "main"));
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_read_is_not_gone() {
    use std::os::unix::fs::PermissionsExt as _;
    let b = Sandbox::new();
    let closed = b.dir.join("closed");
    std::fs::create_dir_all(closed.join("p")).unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    b.save(&[entry("p", &closed.join("p"), None, 0)]);
    let done = b.tidy(Options {
        apply: true,
        projects: true,
        ..Options::default()
    });
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(done.removed.is_empty(), "{:?}", done.removed);
}

#[test]
fn edits_made_while_reconciling_survive() {
    let b = Sandbox::new();
    incident(&b);
    let lists = gather_local(&b.load());
    std::thread::scope(|s| {
        s.spawn(|| run(&b.registry, &lists, &apply()).unwrap());
        for i in 0..8 {
            let b = &b;
            s.spawn(move || {
                edit_at(&b.registry, |all| {
                    all.push(entry(&format!("new-{i}"), &b.dir.join("repo-b"), None, 0));
                    Ok(())
                })
                .unwrap();
            });
        }
    });
    let after = b.load();
    assert_eq!(after.iter().filter(|e| e.id.starts_with("new-")).count(), 8);
    assert_eq!(after.len(), 43);
}
