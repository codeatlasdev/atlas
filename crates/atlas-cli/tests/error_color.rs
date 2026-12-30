//! The `error:` of a failed command is red on a terminal only. Over a pipe (an ssh command a desktop reads, a CI log, a
//! file) and under `NO_COLOR` it is plain words: the desktop shows what a crew server's `atlas` printed as the reason a
//! server is offline, and it showed `[1;31merror: [0m` (1.5.0-alpha.31).

use std::process::Command;

fn failing(no_color: bool) -> String {
    let home = std::env::temp_dir().join(format!("atlas-cli-error-color-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_atlas"));
    // `hostd --status` with no daemon running is the plainest command that fails with an `error:` line.
    c.args(["hostd", "--status", "--dir"])
        .arg(&home)
        .env("ATLAS_LANG", "en")
        .env_remove("ATLAS_HOSTD_DIR")
        .env_remove("FORCE_COLOR")
        .env_remove("CLICOLOR_FORCE");
    if no_color {
        c.env("NO_COLOR", "1");
    } else {
        c.env_remove("NO_COLOR");
    }
    let out = c.output().unwrap();
    assert!(!out.status.success());
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_failure_printed_to_a_pipe_has_no_color_codes() {
    let text = failing(false);
    assert!(text.contains("error:"), "{text:?}");
    assert!(!text.contains('\x1b'), "{text:?}");
}

#[test]
fn no_color_keeps_the_failure_plain() {
    let text = failing(true);
    assert!(text.contains("error:"), "{text:?}");
    assert!(!text.contains('\x1b'), "{text:?}");
}
