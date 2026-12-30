//! What a removal, a save, a `gc` and a new worktree must not get wrong.

use std::path::Path;
use std::time::{Duration, SystemTime};

use super::work_tests::{git, world, write};
use super::{done, gc, journal, save};

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn age(path: &Path, hours: u64) {
    let then = SystemTime::now() - Duration::from_secs(hours * 3600);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(then)
        .unwrap();
}

#[tokio::test]
async fn a_removal_killed_after_the_files_moved_is_undone_by_restore_and_by_done() {
    for by_done in [false, true] {
        let w = world();
        let wt = w.make("a").await;
        write(&wt, "kept.txt", "changed");
        write(&wt, "notes.local", "only here");
        write(&wt, "new.txt", "new");
        std::fs::remove_file(wt.join("gone.txt")).unwrap();
        w.save("a").await;
        // The process dies here: git has not removed anything and nothing was put back.
        let files = ["kept.txt", "notes.local", "new.txt"].map(String::from);
        drop(
            journal::stash(
                &w.ctx.base,
                &w.repo,
                &wt,
                files.into(),
                vec!["gone.txt".into()],
            )
            .await
            .unwrap(),
        );
        git(&wt, &["checkout", "-q", "--", "."]);

        if by_done {
            w.done("a").await.unwrap();
        }
        let repo = w.open().await;
        journal::restore(&w.ctx, &repo, "a", false).await.unwrap();
        assert_eq!(read(&wt, "kept.txt"), "changed", "by done: {by_done}");
        assert_eq!(read(&wt, "notes.local"), "only here");
        assert_eq!(read(&wt, "new.txt"), "new");
        assert!(!wt.join("gone.txt").exists());
    }
}

#[tokio::test]
async fn what_the_archive_hook_writes_is_kept() {
    let w = world();
    write(
        &w.repo,
        "atlas.yaml",
        "name: shop\nservices:\n  api: { command: 'true' }\nworktree:\n  archive: 'echo archived >> gone.txt'\n",
    );
    let wt = w.make("a").await;
    write(&wt, "kept.txt", "changed");
    w.save("a").await;
    w.done("a").await.unwrap();
    let repo = w.open().await;
    journal::restore(&w.ctx, &repo, "a", false).await.unwrap();
    assert_eq!(read(&wt, "gone.txt"), "base\narchived\n");
}

#[tokio::test]
async fn a_folder_is_not_disposable_for_its_name() {
    let w = world();
    let wt = w.make("a").await;
    for rel in [
        ".wrangler/state/d1.sqlite",
        "dist/report.txt",
        "build/x",
        "coverage/y",
        ".logs/z",
    ] {
        write(&wt, rel, rel);
    }
    w.done("a").await.unwrap();
    let repo = w.open().await;
    journal::restore(&w.ctx, &repo, "a", false).await.unwrap();
    for rel in [
        ".wrangler/state/d1.sqlite",
        "dist/report.txt",
        "build/x",
        "coverage/y",
        ".logs/z",
    ] {
        assert_eq!(read(&wt, rel), rel);
    }
}

#[tokio::test]
async fn a_save_never_sends_an_untracked_key_and_done_treats_it_as_a_secret() {
    let w = world();
    write(&w.repo, "fixture.pem", "public fixture");
    git(&w.repo, &["add", "fixture.pem"]);
    git(&w.repo, &["commit", "-qm", "fixture"]);
    git(&w.repo, &["push", "-q", "origin", "main"]);
    let wt = w.make("a").await;
    write(&wt, "fixture.pem", "changed fixture");
    let secrets = [
        ".npmrc",
        "conf/id_ed25519",
        "conf/server.key",
        "credentials-prod.json",
    ];
    for rel in secrets {
        write(&wt, rel, "SECRET");
    }
    write(&wt, "conf/id_ed25519.pub", "public");

    let saved = w.save("a").await;
    assert_eq!(saved.not_sent, secrets);
    let origin = w.root.join("origin.git");
    let sent = git(&origin, &["ls-tree", "-r", "--name-only", "backup/a"]);
    assert!(
        secrets.iter().all(|s| !sent.contains(&format!("{s}\n"))),
        "{sent}"
    );
    assert!(sent.contains("id_ed25519.pub"), "{sent}");
    assert_eq!(
        git(&origin, &["show", "backup/a:fixture.pem"]),
        "changed fixture"
    );
    assert_eq!(w.refused("a", &wt).await, "wt.env");
}

#[tokio::test]
async fn a_local_save_stays_on_this_disk_and_is_proof_enough() {
    let w = world();
    let wt = w.make("a").await;
    write(&wt, "new.txt", "new");
    let repo = w.open().await;
    let saved = save::save(repo.get("a").unwrap(), true, false)
        .await
        .unwrap();
    assert_eq!(saved.remote, None);
    let origin = git(
        &w.root.join("origin.git"),
        &["branch", "--list", "backup/*"],
    );
    assert_eq!(origin, "");
    assert_eq!(w.done("a").await.unwrap().proof, done::Proof::Saved);
}

#[tokio::test]
async fn gc_trims_only_what_nobody_worked_in_for_a_day() {
    let w = world();
    let wt = w.make("a").await;
    write(&wt, "node_modules/x/index.js", "x");
    write(&wt, "new.txt", "work");
    let day = Duration::from_secs(24 * 3600);
    let repo = w.open().await;
    let rows = gc::gc(&w.ctx, &repo, true, day, None, &|_| {})
        .await
        .unwrap();
    assert_eq!(rows[0].action, gc::Action::Keep);
    assert!(wt.join("node_modules/x/index.js").is_file());

    let git_dir = git(&wt, &["rev-parse", "--absolute-git-dir"]);
    let git_dir = Path::new(git_dir.trim());
    for path in [
        git_dir.join("index"),
        git_dir.join("logs/HEAD"),
        wt.join("new.txt"),
    ] {
        age(&path, 30);
    }
    let rows = gc::gc(&w.ctx, &repo, false, day, None, &|_| {})
        .await
        .unwrap();
    assert_eq!(rows[0].action, gc::Action::Trim);
    assert!(rows[0].last_used.is_some());
}

#[tokio::test]
async fn a_new_worktree_fetches_only_a_stale_base_and_says_how_old_it_is() {
    let w = world();
    git(&w.repo, &["fetch", "-q", "origin"]);
    let other = w.root.join("other");
    git(&w.root, &["clone", "-q", "origin.git", "other"]);
    super::work_tests::identify(&other);
    write(&other, "kept.txt", "newer\n");
    git(&other, &["commit", "-qam", "newer"]);
    git(&other, &["push", "-q", "origin", "main"]);

    let repo = w.open().await;
    let make = |name: &'static str| {
        super::new::new(
            &w.ctx,
            &repo,
            super::new::New {
                name,
                ..Default::default()
            },
        )
    };
    let fresh = make("fresh").await.unwrap();
    assert_eq!(read(Path::new(&fresh.path), "kept.txt"), "base\n");
    assert!(fresh.base_age_secs.is_some_and(|s| s < 300), "{fresh:?}");

    age(&w.repo.join(".git/FETCH_HEAD"), 1);
    let stale = make("stale").await.unwrap();
    assert_eq!(read(Path::new(&stale.path), "kept.txt"), "newer\n");
}

/// No `worktree.setup`: a new worktree installs where the others have `node_modules` beside a tracked lockfile.
#[tokio::test]
async fn a_worktree_without_a_declared_setup_installs_from_a_shared_store() {
    use std::os::unix::fs::PermissionsExt;
    let w = world();
    for rel in [
        "bun.lock",
        "apps/desktop/bun.lock",
        "tools/x/pnpm-lock.yaml",
        "unused/bun.lock",
        "npm/package-lock.json",
    ] {
        write(&w.repo, rel, "");
    }
    git(&w.repo, &["add", "."]);
    git(&w.repo, &["commit", "-qm", "locks"]);
    git(&w.repo, &["push", "-q", "origin", "main"]);
    for dir in ["", "apps/desktop/", "tools/x/", "npm/"] {
        write(&w.repo, &format!("{dir}node_modules/.bin/t"), "");
    }
    write(&w.repo, "node_modules/.bun/keep", "");
    std::os::unix::fs::symlink(&w.root, w.repo.join("node_modules/.bun/linked")).unwrap();

    let bin = w.root.join("bin");
    let log = w.root.join("installs.log");
    for name in ["bun", "pnpm"] {
        let script = format!(
            "#!/bin/sh\necho \"$(pwd -P) {name} $*\" >> '{}'\ncase \"$(pwd -P)\" in */desktop) echo broken lock >&2; exit 3;; esac\n",
            log.display()
        );
        write(&bin, name, &script);
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut probe = atlas_core::login_env::current();
    // The rest of the PATH stays: the probe is process-wide, and the tests beside this one need `cargo`.
    let rest = probe.path().unwrap_or("/usr/bin:/bin");
    let path = format!("{}:{rest}", bin.display());
    probe.vars.retain(|(k, _)| k != "PATH");
    probe.vars.push(("PATH".into(), path));
    let _probe = atlas_core::login_env::install(probe);
    let installs = |wt: &Path| {
        let mut lines: Vec<String> = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix(&format!("{}", wt.display())))
            .map(str::to_string)
            .collect();
        lines.sort();
        lines
    };

    let repo = w.open().await;
    let new = |name: &'static str| {
        super::new::new(
            &w.ctx,
            &repo,
            super::new::New {
                name,
                ..Default::default()
            },
        )
    };
    let made = new("a").await.unwrap();
    let wt = Path::new(&made.path);
    let expected = [
        " bun install --frozen-lockfile",
        "/apps/desktop bun install --frozen-lockfile",
        "/tools/x pnpm install --frozen-lockfile",
    ];
    assert_eq!(installs(wt), expected);
    assert_eq!(made.setup["ok"], false);
    assert_eq!(
        made.setup["folders"],
        serde_json::json!([".", "apps/desktop", "tools/x"])
    );
    let message = made.setup["message"].as_str().unwrap();
    assert!(
        message.contains("apps/desktop") && message.contains("broken lock"),
        "{message}"
    );
    assert!(wt.join("kept.txt").is_file() && !wt.join("node_modules/.bin/t").exists());

    w.done("a").await.unwrap();
    std::fs::remove_file(&log).unwrap();
    journal::restore(&w.ctx, &w.open().await, "a", false)
        .await
        .unwrap();
    assert_eq!(installs(wt), expected, "restore installs too");

    std::fs::remove_file(bin.join("pnpm")).unwrap();
    let made = new("b").await.unwrap();
    let message = made.setup["message"].as_str().unwrap();
    assert!(
        message.contains("pnpm install --frozen-lockfile"),
        "{message}"
    );
}

/// The primary checkout of this repository is often swept: the finished `target/` is in some worktree.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn target_is_seeded_from_a_worktree_that_has_one() {
    let w = world();
    write(
        &w.repo,
        "Cargo.toml",
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n[workspace]\n",
    );
    write(
        &w.repo,
        "Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"shop\"\nversion = \"0.1.0\"\n",
    );
    write(&w.repo, "src/lib.rs", "");
    git(&w.repo, &["add", "Cargo.toml", "Cargo.lock", "src"]);
    git(&w.repo, &["commit", "-qm", "crate"]);
    git(&w.repo, &["push", "-q", "origin", "main"]);
    write(&w.repo, "target/CACHEDIR.TAG", "");
    let donor = w.make("donor").await;
    let unit = "target/build/debug/build/serde/0123456789abcdef/x";
    write(&donor, "target/build/debug/.cargo-lock", "");
    write(&donor, unit, "unit");
    let wt = w.make("a").await;
    assert_eq!(read(&wt, unit), "unit");
}
