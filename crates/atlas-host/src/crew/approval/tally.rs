//! The gate's tally of a turn the keeper holds (`engine::held`, #1574): kept in a file beside the turn, so that the hostd
//! that takes the turn up checks the engine's stream against what the one before it allowed.

use serde_json::Value;

use super::{GateTally, State};

/// The line of a [`GateTally::log`] that says the gate reported in; every other line is an allow, a JSON string.
pub(super) const GATE_READY: &str = "ready";

impl GateTally {
    pub(super) fn note(&self, line: &str) {
        let Some(path) = &self.log else {
            return;
        };
        // tree-access: hostd's own file in its store
        let mut o = std::fs::OpenOptions::new();
        o.append(true).create(true);
        atlas_core::sys::no_follow(atlas_core::sys::owner_only(&mut o));
        // tree-access: hostd's own file in its store
        let written = o
            .open(path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes()));
        // What is missing after a restart trips the wire: the safe side.
        if let Err(e) = written {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot note what a gate decided: {e}");
        }
    }
}

impl State {
    /// Keep the tally of `pane`'s turn in `log`, without the values of `hide`.
    #[cfg(unix)]
    pub(crate) fn gate_keep(&self, pane: &str, log: std::path::PathBuf, hide: Vec<String>) {
        if let Some(t) = self.gate.lock().get_mut(pane) {
            (t.log, t.hide) = (Some(log), hide);
        }
    }

    /// The tally of a turn an earlier hostd began, from what it kept in `log` (none yet: nothing was decided). `Err`: it
    /// cannot be read, and the turn is not one to take up.
    #[cfg(unix)]
    pub(crate) fn gate_restore(
        &self,
        pane: &str,
        nonce: &str,
        log: std::path::PathBuf,
        hide: Vec<String>,
    ) -> std::io::Result<()> {
        // tree-access: hostd's own file in its store
        let mut o = std::fs::OpenOptions::new();
        o.read(true);
        atlas_core::sys::no_follow(&mut o);
        // tree-access: hostd's own file in its store
        let text = match o.open(&log) {
            Ok(mut f) => {
                let mut text = String::new();
                // tree-access: the same file
                std::io::Read::read_to_string(&mut f, &mut text)?;
                text
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let mut tally = GateTally {
            nonce: nonce.to_string(),
            log: Some(log),
            hide,
            ..GateTally::default()
        };
        // A last line cut short is in doubt too.
        if !text.is_empty() && !text.ends_with('\n') {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        for line in text.lines() {
            if line == GATE_READY {
                tally.ready = true;
            } else {
                let key: String = serde_json::from_str(line)?;
                *tally.allowed.entry(key).or_default() += 1;
            }
        }
        self.gate.lock().insert(pane.to_string(), tally);
        Ok(())
    }

    /// [`engine::gate::fingerprint`] of a call of `pane`'s turn, its secrets written over as the turn's journal has them.
    pub(crate) fn gate_fingerprint(&self, pane: &str, tool: &str, input: &Value) -> Option<String> {
        #[cfg(unix)]
        {
            let hide = self.gate.lock().get(pane).map(|t| t.hide.clone());
            if let Some(hide) = hide.filter(|h| !h.is_empty()) {
                let mut bytes = serde_json::to_vec(input).ok()?;
                if super::super::engine::held::redact(&mut bytes, &hide) {
                    let input = serde_json::from_slice(&bytes).ok()?;
                    return super::super::engine::gate::fingerprint(tool, &input);
                }
            }
        }
        #[cfg(windows)]
        let _ = pane;
        super::super::engine::gate::fingerprint(tool, input)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::json;

    use super::super::GateTrip;
    use super::State;

    // #1574: the gate's tally of a held turn outlives hostd: what was allowed and not yet seen is still allowed, once, the
    // hooks still count as reported, no secret is on disk, and a cut file is not trusted.
    #[test]
    fn a_held_turns_tally_is_the_same_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("t.gate");
        let hide = vec!["s3cr3t-value".to_string()];
        let before = State::default();
        let nonce = before.gate_begin("p");
        before.gate_keep("p", log.clone(), hide.clone());
        assert!(before.gate_ready("p", &nonce));
        let call = json!({"command": "echo s3cr3t-value"});
        before.gate_decided("p", before.gate_fingerprint("p", "Bash", &call));
        assert!(!std::fs::read_to_string(&log).unwrap().contains("s3cr3t"));

        let after = State::default();
        after
            .gate_restore("p", &nonce, log.clone(), hide.clone())
            .unwrap();
        // The stream is read as the journal has it, the secret written over.
        let shown = json!({"command": "echo ************"});
        let fp = || after.gate_fingerprint("p", "Bash", &shown);
        assert_eq!(after.gate_seen("p", true, fp(), "/w"), None);
        assert_eq!(
            after.gate_seen("p", true, fp(), "/w"),
            Some(GateTrip::Ungated)
        );
        std::fs::write(&log, "ready").unwrap();
        assert!(after.gate_restore("p", &nonce, log, hide).is_err());
    }
}
