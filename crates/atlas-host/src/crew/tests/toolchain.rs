//! `crew_toolchain_status` and `crew_toolchain_record` (#990) through a real hostd on a real spawn helper rig: what the
//! shared Rust home holds, what the crew's projects pin that it lacks, the audit line of a sync, and the fixtures the
//! desktop and the phone read (`testdata/crew/crew_toolchain.json`, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::toolchain`).

use serde_json::{Value, json};

use super::fixture::{daemon, daemon_with};
use super::guards::project;
use super::isolation::{create, slug_dir};
use super::profiles::install_toolchain;
use crate::crew::spawn::testing::rig;

const PIN: &str = "[toolchain]\nchannel = \"1.100.0\"\ncomponents = [\"rustfmt\", \"clippy\"]\ntargets = [\"aarch64-apple-darwin\"]\n";
const HOME: &[&str] = &[
    "cargo-x86_64-unknown-linux-gnu",
    "rustc-x86_64-unknown-linux-gnu",
    "rust-std-x86_64-unknown-linux-gnu",
];

/// The reply with the rig's temp path of the home replaced by the server's real one: a fixture is the same on every machine.
fn stable(mut v: Value) -> Value {
    if v.get("rustup_home").is_some() {
        v["rustup_home"] = json!(crate::crew::spawn::layout::RUSTUP_HOME);
    }
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn the_status_names_what_the_shared_home_holds_and_each_project_pin_it_lacks_and_is_the_apps_fixture()
 {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon_with(&tmp.path().join("hostd"), Some(r.setup())).await;
    // An isolated crewmate works only inside its own directory: the project is a folder there.
    let id = create(&client, "Guarded").await;
    let proj = project(&slug_dir(&r, &id));
    std::fs::write(proj.join("rust-toolchain.toml"), PIN).unwrap();
    client
        .call(
            "crewmate_update",
            json!({"id": id, "project": {"kind": "path", "path": proj.to_string_lossy()}}),
        )
        .await
        .unwrap();

    // Nothing installed: one project, wholly missing, with the command that fixes it.
    let none = client
        .call("crew_toolchain_status", json!({}))
        .await
        .unwrap();
    assert_eq!(none["isolated"], true);
    assert_eq!(none["proxies"], false);
    assert_eq!(none["toolchains"], json!([]));
    let p = &none["projects"][0];
    assert_eq!(p["channel"], "1.100.0");
    assert_eq!(p["met"], false);
    assert_eq!(p["missing"]["toolchain"], true);
    assert_eq!(
        p["fix"],
        "atlas crew toolchain sync <ssh-target> --channel 1.100.0 --component rustfmt --component clippy --target aarch64-apple-darwin"
    );
    assert_eq!(none["projects"].as_array().unwrap().len(), 1);

    // The channel and rustfmt, no clippy and no target.
    let mut have = HOME.to_vec();
    have.push("rustfmt-preview-x86_64-unknown-linux-gnu");
    install_toolchain(&r.rustup_home(), &have);
    let partial = client
        .call("crew_toolchain_status", json!({}))
        .await
        .unwrap();
    assert_eq!(
        partial["toolchains"][0]["name"],
        "1.100.0-x86_64-unknown-linux-gnu"
    );
    let p = &partial["projects"][0];
    assert_eq!(
        p["missing"],
        json!({"toolchain": false, "components": ["clippy"], "targets": ["aarch64-apple-darwin"]})
    );
    assert_eq!(p["met"], false);

    // All of it, and the proxies: met.
    have.extend([
        "clippy-preview-x86_64-unknown-linux-gnu",
        "rust-std-aarch64-apple-darwin",
    ]);
    install_toolchain(&r.rustup_home(), &have);
    let bin = r.rustup_home().parent().unwrap().join("cargo/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("rustup"), "").unwrap();
    let met = client
        .call("crew_toolchain_status", json!({}))
        .await
        .unwrap();
    assert_eq!(met["proxies"], true);
    assert_eq!(met["projects"][0]["met"], true);
    assert_eq!(
        met["projects"][0]["missing"],
        json!({"toolchain": false, "components": [], "targets": []})
    );

    // A server whose crewmates are not their own users has no shared home.
    let tmp2 = tempfile::tempdir().unwrap();
    let plain = daemon(&tmp2.path().join("hostd")).await;
    let not_isolated = plain
        .call("crew_toolchain_status", json!({}))
        .await
        .unwrap();
    assert_eq!(not_isolated, json!({"isolated": false}));

    let value = json!({
        "none": stable(none),
        "partial": stable(partial),
        "met": stable(met),
        "not_isolated": not_isolated,
    });
    super::contract::check("crew_toolchain.json", &value);
}

// What `atlas crew toolchain sync` tells hostd after it installed: one audit line with what was installed. A name
// that is not one (it ends in an audit line and in a command a person copies) is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_sync_is_audited_with_what_it_installed_and_a_bad_name_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    client
        .call(
            "crew_toolchain_record",
            json!({"channel": "1.100.0", "components": ["rustfmt", "clippy"], "targets": ["aarch64-apple-darwin"]}),
        )
        .await
        .unwrap();
    let audit = client
        .call(
            "crew_audit",
            json!({"kind": "toolchain_synced", "limit": 10}),
        )
        .await
        .unwrap();
    let entries = audit["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{audit}");
    assert_eq!(entries[0]["channel"], "1.100.0");
    assert_eq!(entries[0]["components"], json!(["rustfmt", "clippy"]));
    assert_eq!(entries[0]["targets"], json!(["aarch64-apple-darwin"]));
    for bad in [
        json!({"channel": "1.100.0; id"}),
        json!({"channel": "1.100.0", "components": ["a b"]}),
        json!({"channel": ""}),
    ] {
        assert!(
            client
                .call("crew_toolchain_record", bad.clone())
                .await
                .is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        client
            .call(
                "crew_audit",
                json!({"kind": "toolchain_synced", "limit": 10})
            )
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
