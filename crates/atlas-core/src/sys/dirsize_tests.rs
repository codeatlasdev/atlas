use super::*;
use std::fs;
use std::path::{Path, PathBuf};

/// The definition the sizes keep: the logical length of every name that is no folder, links as themselves.
fn by_lstat(path: &Path) -> u64 {
    let Ok(m) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !m.is_dir() {
        return m.len();
    }
    fs::read_dir(path)
        .unwrap()
        .map(|e| by_lstat(&e.unwrap().path()))
        .sum()
}

fn write(path: &Path, bytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![7u8; bytes]).unwrap();
}

#[test]
fn hard_links_clones_links_sparse_and_compressed_files_count_as_a_walk_of_lstat_counts_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tree");
    write(&root.join("a/file"), 1000);
    fs::hard_link(root.join("a/file"), root.join("a/hard")).unwrap();
    // More entries than one bulk read returns, with long names.
    for i in 0..3000 {
        write(
            &root.join(format!("many/entry-with-a-rather-long-name-{i:05}")),
            3,
        );
    }
    let sparse = fs::File::create(root.join("sparse")).unwrap();
    sparse.set_len(5_000_000).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("a/file", root.join("to-file")).unwrap();
        std::os::unix::fs::symlink("a", root.join("to-dir")).unwrap();
        std::os::unix::fs::symlink("nowhere", root.join("dangling")).unwrap();
    }
    #[cfg(target_os = "macos")]
    {
        let run = |program: &str, args: &[&str]| {
            assert!(
                std::process::Command::new(program)
                    .args(args)
                    .current_dir(&root)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        run("cp", &["-c", "a/file", "a/clone"]);
        write(&root.join("plain"), 200_000);
        run("ditto", &["--hfsCompression", "plain", "compressed"]);
    }
    let want = by_lstat(&root);
    assert!(want > 5_000_000);
    assert_eq!(size(&root), want);
    let file = root.join("a/file");
    assert_eq!(
        sizes(&[root.clone(), file, tmp.path().join("missing")]),
        [want, 1000, 0],
        "a file is its own size, what is not there is nothing"
    );
}

#[test]
fn a_folder_that_vanishes_while_the_walk_runs_counts_as_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tree");
    write(&root.join("keep/a"), 10);
    write(&root.join("gone/b"), 1000);
    let victim = root.join("gone");
    let got = walk(&[root], 4, &|dir: &Path| {
        if dir.ends_with("gone") {
            fs::remove_dir_all(&victim).unwrap();
        }
        list(dir)
    });
    assert_eq!(got, [10]);
}

#[test]
fn every_root_keeps_its_own_total_however_many_workers() {
    let tmp = tempfile::tempdir().unwrap();
    let roots: Vec<PathBuf> = (0..20)
        .map(|i| {
            let root = tmp.path().join(format!("r{i}"));
            for d in 0..5 {
                write(&root.join(format!("d{d}/sub/f")), i + 1);
            }
            root
        })
        .collect();
    let want: Vec<u64> = (0..20).map(|i| 5 * (i + 1)).collect();
    for workers in [1, 8] {
        assert_eq!(walk(&roots, workers, &list), want, "{workers} workers");
    }
}

#[cfg(unix)]
#[test]
fn what_deleting_gives_back_leaves_out_what_another_name_or_a_clone_keeps() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tree");
    write(&root.join("own/file"), 1 << 20);
    write(&tmp.path().join("outside"), 1 << 20);
    fs::hard_link(tmp.path().join("outside"), root.join("linked")).unwrap();
    #[cfg(target_os = "macos")]
    assert!(
        std::process::Command::new("cp")
            .arg("-c")
            .arg(tmp.path().join("outside"))
            .arg(root.join("cloned"))
            .status()
            .unwrap()
            .success()
    );
    let kept = root.join("own/file");

    let found = reclaimable(&[root.clone(), kept.clone()], None);

    // Only the one file nothing else holds, give or take the file system's rounding.
    for freed in &found {
        assert!(freed.whole);
        assert!(
            (1 << 20..(1 << 20) + (64 << 10)).contains(&freed.bytes),
            "{found:?}"
        );
    }

    let late = reclaimable(&[root], Some(std::time::Instant::now()));
    assert_eq!(
        late,
        [Freed {
            bytes: 0,
            whole: false
        }],
        "nothing listed is nothing claimed"
    );
}
