//! What this machine has seen of each server: the pin file and its records.

use super::*;

// ── the pins of this machine ─────────────────────────────────────────────────

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct PinFile {
    pub(super) servers: BTreeMap<String, ServerPins>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct ServerPins {
    pub(super) key_id: String,
    pub(super) pins: Vec<PinRec>,
    /// Logs whose pin was dropped because the crew log said the crewmate was deleted. One that comes back is a change:
    /// a deletion is not a way to get a new log pinned without a word.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) gone: Vec<String>,
    /// `crewmate_deleted` lines of the crew log this machine has proven, so a deletion proven in one run still answers
    /// the `no_log` of a later one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) deletions: Vec<String>,
    /// Logs proven only part of the way (`more`) and how long they have been.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) behind: Vec<BehindRec>,
    /// Deletion lines of the crew log for crewmates whose log was still there when it was proven: someone wrote that
    /// line. Evidence of tampering that outlives the sync that saw it: verify keeps saying it (exit 1) until the owner
    /// accepts it (`accept`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) contradicted: Vec<Contradiction>,
    /// More such lines were found than [`MAX_CONTRADICTED`] keeps (or one that cannot be listed): still an alert, until
    /// the owner accepts everything.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) contradicted_more: bool,
    /// The lines the owner accepted: a proof that reaches one again (the pinned crew line is the first line of the next
    /// proof) is not reported a second time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) accepted_lines: Vec<Contradiction>,
}

/// A `crewmate_deleted` line of the crew log (its `seq` and the hash of the line) for a crewmate whose log is still
/// there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Contradiction {
    pub(super) id: String,
    pub(super) seq: u64,
    pub(super) hash: String,
}

/// The most contradictions kept, and the most accepted lines remembered.
pub(super) const MAX_CONTRADICTED: usize = 100;

pub(super) const MAX_ACCEPTED_LINES: usize = 200;

/// A crewmate id as hostd writes it: one plain path component.
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A log that is in `more`: since when, for how many runs, and how far from its head it was the run before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BehindRec {
    pub(super) log: String,
    pub(super) since: u64,
    pub(super) syncs: u32,
    pub(super) gap: u64,
}

/// The most proven deletion lines kept.
pub(super) const MAX_DELETIONS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PinRec {
    pub(super) log: String,
    pub(super) seq: u64,
    pub(super) hash: String,
    /// When this machine saw it (unix seconds).
    pub(super) seen: u64,
}

impl PinRec {
    pub(super) fn pin(&self) -> Pin {
        Pin {
            log: self.log.clone(),
            seq: self.seq,
            hash: self.hash.clone(),
        }
    }
}

/// The most pins a server answers in one call (`atlas_host::crew::audit`'s bound): a machine asks in batches of this.
pub(super) const BATCH: usize = 64;

pub(super) fn pin_path() -> PathBuf {
    atlas_core::paths::atlas_home().join("crew-audit-pins.json")
}

pub(super) fn load_pins(path: &Path) -> PinFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub(super) fn save_pins(path: &Path, f: &PinFile) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    atlas_core::fs::write_atomic(
        path,
        serde_json::to_string_pretty(f)?.as_bytes(),
        atlas_core::fs::Mode::Exact(0o600),
    )
    .with_context(|| path.display().to_string())
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_survive_a_round_trip_and_a_damaged_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pins.json");
        let mut f = PinFile::default();
        f.servers.insert(
            "me@srv".into(),
            ServerPins {
                key_id: "SHA256:x".into(),
                pins: vec![PinRec {
                    log: "crew".into(),
                    seq: 4,
                    hash: "a".repeat(64),
                    seen: 9,
                }],
                gone: vec!["crewmate:x".into()],
                contradicted: vec![Contradiction {
                    id: "y".into(),
                    seq: 3,
                    hash: "h".into(),
                }],
                deletions: vec!["{}".into()],
                behind: vec![BehindRec {
                    log: "crew".into(),
                    since: 1,
                    syncs: 2,
                    gap: 7,
                }],
                contradicted_more: true,
                accepted_lines: vec![Contradiction {
                    id: "z".into(),
                    seq: 5,
                    hash: "g".into(),
                }],
            },
        );
        save_pins(&p, &f).unwrap();
        assert_eq!(load_pins(&p).servers["me@srv"].pins[0].seq, 4);
        assert_eq!(load_pins(&p).servers["me@srv"].gone, ["crewmate:x"]);
        assert_eq!(load_pins(&p).servers["me@srv"].contradicted[0].seq, 3);
        assert!(load_pins(&p).servers["me@srv"].contradicted_more);
        assert_eq!(load_pins(&p).servers["me@srv"].accepted_lines[0].seq, 5);
        assert_eq!(load_pins(&p).servers["me@srv"].behind[0].gap, 7);
        assert_eq!(load_pins(&p).servers["me@srv"].deletions, ["{}"]);
        std::fs::write(&p, "{not json").unwrap();
        assert!(load_pins(&p).servers.is_empty());
    }
}
