//! The measuring rig of the phone against a real hostd (`apps/mobile/test/rig/hostd_rig_test.dart`): this side only
//! gives it the fake home (no test starts the owner's engines) and the binary. Ignored: it needs Flutter and the
//! phone's native library (`cargo build --manifest-path apps/mobile/native/Cargo.toml`), and it takes minutes.
//!
//! `cargo test -p atlas-cli --test hostd phone_rig -- --ignored --nocapture`

use super::common::{BIN, fake_home};

#[test]
#[ignore = "needs Flutter and the phone's native library: a measurement, run by hand"]
fn phone_rig() {
    let root = tempfile::tempdir().unwrap();
    let mobile = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/mobile");
    let status = std::process::Command::new("flutter")
        .args(["test", "--no-pub", "-j", "1", "--reporter", "expanded"])
        .arg("test/rig/hostd_rig_test.dart")
        .current_dir(mobile)
        .envs(fake_home(root.path()))
        .env("ATLAS_RIG_BIN", BIN)
        .env("ATLAS_RIG_DIR", root.path())
        .status()
        .unwrap();
    assert!(status.success(), "the rig failed: {status}");
}
