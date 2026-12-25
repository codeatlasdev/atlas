//! Crew server registry: `~/.atlas/desktop/crew-servers.json`.
//!
//! Crew servers are remote machines running `atlas hostd` under the `atlas-crew` systemd unit
//! (installed via `atlas crew install`). They are also persisted in `settings.sshHosts` so the
//! existing `remote::keep` reconnection loop handles them automatically on startup.

use atlas_core::sys::CommandExt as _;
use std::path::PathBuf;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt as _, BufReader};

use crate::crew_ssh::ConnectError;
use atlas_i18n::{t, t_in};

pub(crate) mod browsers;
pub(crate) mod engines;
pub(crate) mod install;
pub(crate) mod probe;
pub(crate) mod registry;

#[cfg(test)]
use install::install_argv;
use install::{atlas_command, browsers_argv, pump_install, run_streamed};
#[cfg(test)]
use probe::{ProbeFailure, probe_failure_in};
#[cfg(test)]
use registry::server_ssh_in;
#[cfg(test)]
use registry::set_admin;
use registry::ssh_only;

pub(crate) use registry::{
    CrewServer, Transport, edit_at, host_key, load_at, path, server_ssh, with_iroh,
};

// ─── tests ────────────────────────────────────────────────────────────────────

/// Compares `live` with `testdata/crew/<name>`, the folder of the crew contract fixtures every client reads (written by
/// `atlas-host`'s crew tests and by these); with `UPDATE_FIXTURES=1` the file is written first.
#[cfg(test)]
pub(crate) fn contract_fixture(name: &str, live: &serde_json::Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/crew")
        .join(name);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(live).unwrap() + "\n").unwrap();
    }
    let committed: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("{name} missing: run with UPDATE_FIXTURES=1")),
    )
    .unwrap();
    assert_eq!(
        &committed, live,
        "{name} is stale: re-run with UPDATE_FIXTURES=1"
    );
}

/// The errors the page shows: the sentence is the catalog's in the language asked for, and what another tool
/// said (curl, ssh, the OS) stays as it was, at the end.
#[cfg(test)]
mod error_tests {
    use super::{ProbeFailure, probe_failure_in, set_admin};
    use atlas_i18n::t_in;

    const LANGS: [&str; 2] = ["en", "pt-BR"];

    #[test]
    fn an_unknown_server_is_named_in_the_error_of_every_language() {
        let mut hosts: Vec<super::CrewServer> = Vec::new();
        let err = set_admin(&mut hosts, "atlas-crew@nope", None).unwrap_err();
        assert!(err.contains("atlas-crew@nope"), "{err}");
        for lang in LANGS {
            let text = t_in!(lang, "native_crew_not_registered", host = "atlas-crew@nope");
            assert!(text.contains("atlas-crew@nope"), "{lang}: {text}");
        }
        assert_ne!(
            t_in!("en", "native_crew_not_registered", host = "h"),
            t_in!("pt-BR", "native_crew_not_registered", host = "h")
        );
    }

    #[test]
    fn a_refused_key_reports_the_status_and_not_the_word_invalid() {
        for lang in LANGS {
            for status in [401, 403] {
                let text = probe_failure_in(lang, ProbeFailure::KeyRefused(status));
                assert!(text.contains(&status.to_string()), "{lang}: {text}");
            }
        }
        let en = probe_failure_in("en", ProbeFailure::KeyRefused(401));
        assert!(!en.to_lowercase().contains("invalid"), "{en}");
    }

    #[test]
    fn another_status_is_reported_with_its_number() {
        for lang in LANGS {
            let text = probe_failure_in(lang, ProbeFailure::Status(502));
            assert!(text.contains("502"), "{lang}: {text}");
            assert_ne!(text, probe_failure_in(lang, ProbeFailure::KeyRefused(502)));
        }
    }

    #[test]
    fn a_connection_error_keeps_curls_own_words_at_the_end() {
        let curl = "curl: (6) Could not resolve host: llm.example";
        for lang in LANGS {
            let text = probe_failure_in(lang, ProbeFailure::Connection(curl));
            assert!(text.ends_with(curl), "{lang}: {text}");
        }
    }

    #[test]
    fn an_unreachable_gateway_names_the_address_it_called() {
        let url = "https://llm.example/v1/models";
        for lang in LANGS {
            let text = probe_failure_in(lang, ProbeFailure::Unreachable(url));
            assert!(text.contains(url), "{lang}: {text}");
        }
    }

    #[test]
    fn a_failed_command_names_the_command_and_its_status() {
        for lang in LANGS {
            let text = t_in!(
                lang,
                "native_crew_command_failed",
                command = "atlas crew install",
                status = "exit status: 3"
            );
            assert!(text.contains("atlas crew install"), "{lang}: {text}");
            assert!(text.contains("exit status: 3"), "{lang}: {text}");
        }
    }

    #[test]
    fn an_agent_error_names_the_agent_id() {
        for lang in LANGS {
            for key in ["native_crew_unknown_agent", "native_crew_no_installer"] {
                let mut args = atlas_i18n::Args::new();
                args.set("id", "nope");
                let text = atlas_i18n::translate(lang, key, Some(&args));
                assert!(text.contains("nope"), "{lang} {key}: {text}");
            }
        }
    }
}
