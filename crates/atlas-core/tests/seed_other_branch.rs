//! A seeded worktree runs its own branch, with real cargo builds.
//!
//! Regression: #1474 (cargo#12516). The main checkout builds AFTER the worktree exists, so its
//! artifacts are newer than the worktree's sources; a cloned `target/` then looked fresh and the
//! worktree ran the main checkout's code, with no error and no warning.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use atlas_core::seed;

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn run(dir: &Path, program: &OsString, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{program:?} {args:?} in {dir:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t", "-c"];
    all.extend(["commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
    all.extend(args);
    run(dir, &"git".into(), &all);
}

fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// The sources that differ per branch: the binary, a workspace library, a proc macro and a
/// build script. Every one of them contributes its branch to what the program prints.
fn sources(root: &Path, branch: &str) {
    write(
        &root.join("app/src/main.rs"),
        &format!(
            "fn main() {{ println!(\"bin={branch} lib={{}} mac={{}} script={{}} out={{}} reg={{}}\", \
             lib::VALUE, mac::value!(), env!(\"SCRIPT\"), outdep::VALUE, regdep::VALUE); }}\n"
        ),
    );
    write(
        &root.join("lib/src/lib.rs"),
        &format!("pub const VALUE: &str = \"{branch}\";\n"),
    );
    write(
        &root.join("mac/src/lib.rs"),
        &format!(
            "#[proc_macro]\npub fn value(_: proc_macro::TokenStream) -> proc_macro::TokenStream {{\n    \
             \"\\\"{branch}\\\"\".parse().unwrap()\n}}\n"
        ),
    );
    write(
        &root.join("app/build.rs"),
        &format!(
            "fn main() {{ println!(\"cargo::rerun-if-changed=build.rs\"); \
             println!(\"cargo::rustc-env=SCRIPT={branch}\"); }}\n"
        ),
    );
}

/// `main/` (a cargo workspace in git, built), a path dependency outside it and a registry
/// dependency from a vendored source (no network).
fn fixture(t: &Path) -> PathBuf {
    let root = t.join("main");
    let package = |name: &str, extra: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\n{extra}")
    };
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"app\", \"lib\", \"mac\"]\nresolver = \"2\"\n",
    );
    write(
        &root.join("app/Cargo.toml"),
        &package(
            "app",
            "[dependencies]\nlib = { path = \"../lib\" }\nmac = { path = \"../mac\" }\n\
             outdep = { path = \"../../outdep\" }\nregdep = \"1\"\n",
        ),
    );
    write(&root.join("lib/Cargo.toml"), &package("lib", ""));
    write(
        &root.join("mac/Cargo.toml"),
        &package("mac", "[lib]\nproc-macro = true\n"),
    );
    write(&t.join("outdep/Cargo.toml"), &package("outdep", ""));
    write(
        &t.join("outdep/src/lib.rs"),
        "pub const VALUE: &str = \"out\";\n",
    );
    write(&t.join("vendor/regdep/Cargo.toml"), &package("regdep", ""));
    write(
        &t.join("vendor/regdep/src/lib.rs"),
        "pub const VALUE: &str = \"reg\";\n",
    );
    write(
        &t.join("vendor/regdep/.cargo-checksum.json"),
        "{\"files\":{},\"package\":\"00\"}",
    );
    write(
        &root.join(".cargo/config.toml"),
        &format!(
            "[source.crates-io]\nreplace-with = \"vendored\"\n[source.vendored]\ndirectory = '{}'\n",
            t.join("vendor").display()
        ),
    );
    write(&root.join(".gitignore"), "target\n");
    sources(&root, "main");
    run(&root, &cargo(), &["build", "--offline", "-q"]);
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "init"]);
    root
}

/// Package name → whether cargo compiled something of it, from `--message-format=json`.
fn build(dir: &Path) -> BTreeMap<String, bool> {
    let out = run(
        dir,
        &cargo(),
        &["build", "--offline", "-q", "--message-format=json"],
    );
    let mut built = BTreeMap::new();
    for line in out.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        if v["reason"] != "compiler-artifact" {
            continue;
        }
        let manifest = Path::new(v["manifest_path"].as_str().unwrap());
        let name = manifest.parent().unwrap().file_name().unwrap();
        *built
            .entry(name.to_string_lossy().into_owned())
            .or_default() |= v["fresh"] == false;
    }
    built
}

fn output(dir: &Path) -> String {
    let bin = dir
        .join("target/debug")
        .join(format!("app{}", std::env::consts::EXE_SUFFIX));
    run(dir, &bin.into_os_string(), &[]).trim().to_string()
}

/// A build folder Atlas cannot clean is worth less than a cold build: nothing of it may reach
/// the worktree, not even half cleaned.
#[test]
fn a_cargo_target_in_an_unknown_layout_is_not_seeded() {
    let t = tempfile::tempdir().unwrap();
    let (root, wt) = (t.path().join("main"), t.path().join("wt"));
    for dir in [&root, &wt] {
        write(
            &dir.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        );
        write(&dir.join("src/lib.rs"), "");
    }
    write(&root.join("target/debug/.cargo-lock"), "");
    write(&root.join("target/debug/units/app/bin"), "main's");

    let report = seed::run(&root, &wt, seed::plan(&root, &wt, None));
    if report.skipped == [("target".to_string(), seed::Skip::Unsupported)] {
        return;
    }
    assert_eq!(
        report.skipped,
        [("target".to_string(), seed::Skip::UnknownLayout)]
    );
    let left: Vec<_> = fs::read_dir(&wt)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().contains("target"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// Seeding asks cargo about the worktree: that must not rewrite a tracked lock file, nor leave
/// one behind.
#[test]
fn seeding_never_changes_the_worktree_lock_file() {
    let t = tempfile::tempdir().unwrap();
    let root = fixture(t.path());
    for (name, lock) in [("stale", Some("version = 4\n")), ("unlocked", None)] {
        let wt = t.path().join(name);
        git(
            &root,
            &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
        );
        let file = wt.join("Cargo.lock");
        match lock {
            Some(text) => write(&file, text),
            None => fs::remove_file(&file).unwrap(),
        }
        let report = seed::run(&root, &wt, seed::plan(&root, &wt, None));
        if report.skipped == [("target".to_string(), seed::Skip::Unsupported)] {
            return;
        }
        assert_eq!(fs::read_to_string(&file).ok().as_deref(), lock, "{name}");
        match lock {
            Some(_) => {
                assert!(
                    matches!(&report.skipped[..], [(_, seed::Skip::Failed(why))] if why.contains("--locked")),
                    "{report:?}"
                );
                assert!(!wt.join("target").exists());
            }
            None => assert_eq!(report.seeded, ["target"], "{:?}", report.skipped),
        }
    }
}

#[test]
fn a_seeded_worktree_runs_its_own_branch_after_the_main_checkout_built_again() {
    let t = tempfile::tempdir().unwrap();
    let root = fixture(t.path());
    git(&root, &["checkout", "-q", "-b", "feat"]);
    sources(&root, "feat");
    git(&root, &["commit", "-qam", "feat"]);
    git(&root, &["checkout", "-q", "main"]);
    let wt = t.path().join("wt");
    git(
        &root,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "feat"],
    );

    // The window: the main checkout builds after the worktree's files were written.
    sources(&root, "main2");
    build(&root);
    assert_eq!(
        output(&root),
        "bin=main2 lib=main2 mac=main2 script=main2 out=out reg=reg"
    );

    // Files people keep in target/, beside and inside the build folders.
    for kept in [
        "target/notes.log",
        "target/debug/run.sh",
        "target/debug/note.d",
    ] {
        write(&root.join(kept), "mine");
    }

    let report = seed::run(&root, &wt, seed::plan(&root, &wt, None));
    if report
        .skipped
        .iter()
        .any(|(_, why)| *why == seed::Skip::Unsupported)
    {
        return; // a file system that cannot clone (ext4): nothing is seeded, nothing to prove
    }
    assert_eq!(report.seeded, ["target"], "{:?}", report.skipped);

    let built = build(&wt);
    assert_eq!(
        output(&wt),
        "bin=feat lib=feat mac=feat script=feat out=out reg=reg"
    );
    // Only the workspace and the path dependency compile; the registry dependency is reused.
    let expected = [
        ("app", true),
        ("lib", true),
        ("mac", true),
        ("outdep", true),
        ("regdep", false),
    ];
    assert_eq!(built, expected.map(|(n, c)| (n.to_string(), c)).into());
    for kept in [
        "target/notes.log",
        "target/debug/run.sh",
        "target/debug/note.d",
    ] {
        assert_eq!(fs::read_to_string(wt.join(kept)).unwrap(), "mine", "{kept}");
    }
    assert_eq!(
        output(&root),
        "bin=main2 lib=main2 mac=main2 script=main2 out=out reg=reg",
        "seeding touched the main checkout"
    );
}
