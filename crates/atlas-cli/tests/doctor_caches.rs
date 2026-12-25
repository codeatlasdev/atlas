//! `atlas doctor --hygiene` lists what a cache trim would take, and takes nothing.

use std::fs::{self, File, FileTimes};
use std::process::Command;
use std::time::{Duration, SystemTime};

#[test]
fn doctor_lists_cache_candidates_and_removes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let cache = home.path().join("pip-cache");
    let old = cache.join("http/a/b");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, vec![0u8; 4096]).unwrap();
    let then = SystemTime::now() - Duration::from_secs(60 * 24 * 3600);
    File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_times(FileTimes::new().set_modified(then).set_accessed(then))
        .unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_atlas"));
    c.args(["doctor", "--hygiene", "--json"])
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("ATLAS_HOME", home.path().join(".atlas"))
        .env("PIP_CACHE_DIR", &cache);
    for name in [
        "GOCACHE",
        "CARGO_HOME",
        "npm_config_cache",
        "UV_CACHE_DIR",
        "GRADLE_USER_HOME",
        "XDG_CACHE_HOME",
    ] {
        c.env_remove(name);
    }
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let pip = v["caches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "pip")
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(pip["candidates"]["bytes"], 4096, "{pip}");
    assert!(v.get("cleaners").is_some(), "{v}");
    assert!(old.exists(), "doctor removes nothing");
}
