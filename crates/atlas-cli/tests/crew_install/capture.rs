//! What `update` and its rollback do to a server's capture runtime.

use super::*;

const OLD_RUNNER: &str = "engines: chromium webkit";
const CAP: &str = "lib/atlas-crew/capture";

/// A server on atlas 1.0.0 whose capture runtime is from before the pinned browser, and which can download the new one.
fn old_capture_server() -> World {
    use atlas_host::crew::capture::{BROWSER, NODE_VERSION};
    let w = World::new();
    let old = w.atlas_file("1.0.0", true);
    let o = w.atlas(
        &["install", "me@srv", "--binary", old.to_str().unwrap()],
        "",
    );
    assert!(o.status.success(), "{}", text(&o));

    // The commands a download runs as the crew user are looked for in the server's `PATH`, never this machine's.
    w.fake(
        "sudo",
        &FAKE_SUDO.replace(
            "exec \"$@\"",
            "[ \"$1\" = env ] && { shift; p=${1#PATH=}; shift; exec env \"PATH=$ROOT/bin:$p\" \"$@\"; }\nexec \"$@\"",
        ),
    );
    w.link_real("tail");
    w.link_real("du");
    w.link_real("rmdir");
    w.link_real("unzip");
    w.fake(
        "uname",
        "case \"$1\" in -s) echo Linux;; -m) echo x86_64;; *) echo 'Linux x86_64';; esac",
    );
    w.fake("df", "echo header; echo 'x 1 1 9000000 1% /'");
    w.fake(
        "sha256sum",
        &format!("echo \"{}  $1\"", BROWSER.sha256["linux64"]),
    );
    w.fake(
        "curl",
        "[ -f \"$ROOT/curl-down\" ] && { echo 'curl: (6) Could not resolve host' >&2; exit 6; }\n\
         while [ $# -gt 0 ]; do [ \"$1\" = -o ] && out=$2; shift; done; cp \"$ROOT/browser.zip\" \"$out\"",
    );
    let shell = "zip/chrome-headless-shell-linux64/chrome-headless-shell";
    w.write_exec(shell, "#!/bin/sh\necho 'Google Chrome for Testing'\n");
    assert!(
        Command::new("zip")
            .args(["-qr", "../browser.zip", "."])
            .current_dir(w.root().join("zip"))
            .status()
            .unwrap()
            .success()
    );

    let cap = CAP;
    w.write_exec(
        &format!("{cap}/node/bin/node"),
        &format!("#!/bin/sh\n[ \"$1\" = --version ] && echo v{NODE_VERSION} || cat \"$1\"\n"),
    );
    let old_runtime = [
        "runner.mjs",
        "package.json",
        "package-lock.json",
        "node_modules/playwright/index.js",
        "browsers/chromium-1/chrome",
    ];
    for f in old_runtime {
        w.write_exec(&format!("{cap}/{f}"), "old");
    }
    w.write_exec(&format!("{cap}/runner.mjs"), OLD_RUNNER);
    w.write_exec(
        "lib/atlas-crew/node_modules/keep",
        "not the capture runtime's",
    );

    w
}

fn update_to(w: &World, version: &str) -> String {
    let bin = w.atlas_file(version, true);
    let o = w.atlas(&["update", "me@srv", "--binary", bin.to_str().unwrap()], "");
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    t
}

fn rollback(w: &World) -> String {
    let o = w.atlas(&["update", "me@srv", "--rollback"], "");
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    t
}

/// What the server's capture runtime runs, started the way hostd starts it.
fn captures_with(w: &World) -> String {
    let cap = w.root().join(CAP);
    let o = Command::new(cap.join("node/bin/node"))
        .arg(cap.join("runner.mjs"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// The names in the capture dir that keep something of another release.
fn kept(w: &World) -> Vec<String> {
    std::fs::read_dir(w.root().join(CAP))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("previous") || n.ends_with(".old"))
        .collect()
}

// A rollback is used when something already went wrong: the old hostd asks for webkit, so it must find the runtime it had,
// with no command to remember.
#[test]
fn a_rollback_restores_the_capture_runtime_the_old_release_had() {
    use atlas_host::crew::capture::RUNNER_MJS;
    let w = old_capture_server();
    let t = update_to(&w, "2.0.0");
    assert_eq!(w.read(&format!("{CAP}/runner.mjs")), RUNNER_MJS, "{t}");

    let t = rollback(&w);
    assert_eq!(captures_with(&w), OLD_RUNNER, "{t}");
    assert!(
        w.exists(&format!("{CAP}/browsers/chromium-1/chrome")),
        "{t}"
    );
    assert!(
        w.exists(&format!("{CAP}/node_modules/playwright/index.js")),
        "{t}"
    );
    assert!(!w.exists(&format!("{CAP}/browser")), "{t}");
    assert!(
        t.contains("capture runtime"),
        "rollback does not say what it restored: {t}"
    );

    // Rolling back again flips forward, as the binary does.
    let t = rollback(&w);
    assert_eq!(w.read(&format!("{CAP}/runner.mjs")), RUNNER_MJS, "{t}");
    assert!(w.exists(&format!("{CAP}/browser/version")), "{t}");
    assert!(!w.exists(&format!("{CAP}/node_modules")), "{t}");
}

#[test]
fn each_update_keeps_exactly_the_one_runtime_before_it() {
    use atlas_host::crew::capture::RUNNER_MJS;
    let w = old_capture_server();
    let t = update_to(&w, "2.0.0");
    assert_eq!(kept(&w), ["previous"], "{t}");
    assert!(
        t.contains(" MB "),
        "the update does not say what the kept runtime costs: {t}"
    );
    assert_eq!(w.read(&format!("{CAP}/previous/runner.mjs")), OLD_RUNNER);

    // The same binary again changes nothing a rollback would go to.
    update_to(&w, "2.0.0");
    assert_eq!(w.read(&format!("{CAP}/previous/runner.mjs")), OLD_RUNNER);

    let t = update_to(&w, "3.0.0");
    assert_eq!(kept(&w), ["previous"], "{t}");
    assert_eq!(
        w.read(&format!("{CAP}/previous/runner.mjs")),
        RUNNER_MJS,
        "{t}"
    );
    assert!(
        !w.exists(&format!("{CAP}/previous/node_modules")),
        "two runtimes kept: {t}"
    );
    assert!(!w.exists(&format!("{CAP}/previous/previous")));
}

// A server that has the capture runtime from before the pinned browser (Playwright's package and browsers): `update`
// puts the browser and the runner in place first and only then removes the old files, only inside the capture directory;
// with the download failing, everything that was there is left as it was.
#[test]
fn update_moves_an_old_capture_runtime_to_the_pinned_browser_and_keeps_it_when_the_download_fails()
{
    use atlas_host::crew::capture::{BROWSER, RUNNER_MJS};
    let w = old_capture_server();
    let cap = CAP;
    let old_runtime = [
        "runner.mjs",
        "package.json",
        "package-lock.json",
        "node_modules/playwright/index.js",
        "browsers/chromium-1/chrome",
    ];
    std::fs::write(w.root().join("curl-down"), "").unwrap();
    let new = w.atlas_file("2.0.0", true);
    let o = w.atlas(&["update", "me@srv", "--binary", new.to_str().unwrap()], "");
    let t = text(&o);
    assert!(
        o.status.success(),
        "the update of atlas itself is done: {t}"
    );
    assert!(t.contains("Could not resolve host"), "{t}");
    for f in old_runtime {
        let want = if f == "runner.mjs" { OLD_RUNNER } else { "old" };
        assert_eq!(w.read(&format!("{cap}/{f}")), want, "{f}");
    }
    assert!(!w.exists(&format!("{cap}/browser")));

    std::fs::remove_file(w.root().join("curl-down")).unwrap();
    let newer = w.atlas_file("3.0.0", true);
    let o = w.atlas(
        &["update", "me@srv", "--binary", newer.to_str().unwrap()],
        "",
    );
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert_eq!(
        w.read(&format!("{cap}/browser/version")).trim(),
        BROWSER.version
    );
    assert_eq!(w.read(&format!("{cap}/runner.mjs")), RUNNER_MJS);
    assert!(w.exists(&format!("{cap}/browser.mjs")));
    for gone in [
        "package.json",
        "package-lock.json",
        "node_modules",
        "browsers",
    ] {
        assert!(
            !w.exists(&format!("{cap}/{gone}")),
            "{gone} is still there: {t}"
        );
    }
    assert!(
        w.exists("lib/atlas-crew/node_modules/keep"),
        "removed outside the capture dir"
    );
}
