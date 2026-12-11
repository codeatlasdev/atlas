//! The key a crew server signs its audit with (R14): one ed25519 key, in `<hostd dir>/audit-key.json`, owner-only
//! (0600) and written atomically by hostd, with the same custody as `github-app.json` (`crew::github::app::record`):
//! never `secrets.json`, never an environment variable, never a reply, never the audit. A crewmate that runs as its
//! own user cannot open it; one that runs as the crew user can, like `hostd.token` and every secret today.
//!
//! The file holds the current key and the public half of the retired ones (a rotation drops the old seed, so a
//! stolen file after it cannot sign as the old key either). Created on first use, which is audited
//! (`audit_key_created`, durable).

use std::path::{Path, PathBuf};

use atlas_core::sshsig;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::Audit;
use crate::paths;

const FILE: &str = "audit-key.json";

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    /// `SHA256:…`, the OpenSSH fingerprint.
    id: String,
    /// The OpenSSH public key line.
    public: String,
    /// Hex of the 32-byte seed; only the current key has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seed: Option<String>,
    created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retired_at: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    v: u32,
    keys: Vec<Entry>,
}

/// The public view of the keys: what `crew_audit_key` replies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Public {
    pub key_id: String,
    pub public: String,
    pub created_at: u64,
    pub retired: Vec<Retired>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Retired {
    pub key_id: String,
    pub public: String,
    pub retired_at: u64,
}

/// The current key, with its seed: only the signing functions hold one, and it never reaches a reply or a log.
pub(crate) struct Signer {
    seed: [u8; 32],
    pub key_id: String,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

impl Signer {
    /// An armored sshsig of `data` in `namespace`.
    pub(crate) fn sign(&self, namespace: &str, data: &[u8]) -> std::io::Result<String> {
        sshsig::sign(&self.seed, namespace, data).map_err(std::io::Error::other)
    }
}

fn path(base: &Path) -> PathBuf {
    base.join(FILE)
}

fn load(base: &Path) -> std::io::Result<Option<Record>> {
    match std::fs::read_to_string(path(base)) {
        Ok(t) => serde_json::from_str(&t)
            .map(Some)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn fresh() -> std::io::Result<Entry> {
    let mut seed = [0u8; 32];
    SystemRandom::new()
        .fill(&mut seed)
        .map_err(|_| std::io::Error::other("no randomness for the audit key"))?;
    entry_of(seed)
}

fn entry_of(seed: [u8; 32]) -> std::io::Result<Entry> {
    let public = sshsig::public_of(&seed).map_err(std::io::Error::other)?;
    let blob = sshsig::key_blob(&public);
    Ok(Entry {
        id: sshsig::fingerprint(&blob),
        public: sshsig::public_line(&public, "atlas-audit"),
        seed: Some(hex::encode(seed)),
        created_at: now(),
        retired_at: None,
    })
}

fn signer_of(e: &Entry) -> std::io::Result<Signer> {
    let bytes = hex::decode(e.seed.as_deref().unwrap_or(""))
        .map_err(|_| std::io::Error::other("the audit key is damaged"))?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| std::io::Error::other("the audit key is damaged"))?;
    Ok(Signer {
        seed,
        key_id: e.id.clone(),
    })
}

/// Create the first key if there is none: written to a private temporary file and linked into place, so two
/// processes that race (hostd and `atlas hostd --audit-export`) end with one key and both read it.
fn create(base: &Path) -> std::io::Result<bool> {
    let rec = Record {
        v: 1,
        keys: vec![fresh()?],
    };
    let tmp = base.join(format!("{FILE}.{}.tmp", std::process::id()));
    paths::write_private(&tmp, &serde_json::to_vec_pretty(&rec)?)?;
    let linked = std::fs::hard_link(&tmp, path(base));
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

impl Audit {
    /// The signing key, made on first use (a durable `audit_key_created` line in the crew-wide log says so).
    pub(crate) fn signer(&self) -> std::io::Result<Signer> {
        if load(&self.base)?.is_none() {
            std::fs::create_dir_all(&self.base)?;
            if create(&self.base)?
                && let Some(Entry { id, .. }) =
                    load(&self.base)?.and_then(|r| r.keys.into_iter().last())
            {
                self.record(None, "audit_key_created", json!({"key_id": id}));
            }
        }
        let rec = load(&self.base)?.ok_or_else(|| std::io::Error::other("no audit key"))?;
        let cur = rec
            .keys
            .iter()
            .rev()
            .find(|k| k.seed.is_some())
            .ok_or_else(|| std::io::Error::other("the audit key has no seed"))?;
        signer_of(cur)
    }

    /// The public half of the keys, `None` while none was ever made (`crew_audit_key` makes one first).
    pub(crate) fn public_keys(&self) -> std::io::Result<Public> {
        let cur = self.signer()?;
        let rec = load(&self.base)?.ok_or_else(|| std::io::Error::other("no audit key"))?;
        let cur_entry = rec
            .keys
            .iter()
            .find(|k| k.id == cur.key_id)
            .ok_or_else(|| std::io::Error::other("no audit key"))?;
        Ok(Public {
            key_id: cur.key_id,
            public: cur_entry.public.clone(),
            created_at: cur_entry.created_at,
            retired: rec
                .keys
                .iter()
                .filter(|k| k.retired_at.is_some())
                .map(|k| Retired {
                    key_id: k.id.clone(),
                    public: k.public.clone(),
                    retired_at: k.retired_at.unwrap_or(0),
                })
                .collect(),
        })
    }

    /// Make a new key current. The old one keeps its public half and loses its seed. Audited (durable, crew-wide).
    pub(crate) fn rotate_key(&self) -> std::io::Result<Public> {
        let from = self.signer()?;
        let mut rec = load(&self.base)?.ok_or_else(|| std::io::Error::other("no audit key"))?;
        let t = now();
        for k in rec.keys.iter_mut().filter(|k| k.seed.is_some()) {
            k.seed = None;
            k.retired_at = Some(t);
        }
        let new = fresh()?;
        let to = new.id.clone();
        rec.keys.push(new);
        paths::write_private(&path(&self.base), &serde_json::to_vec_pretty(&rec)?)?;
        self.record(
            None,
            "audit_key_rotated",
            json!({"from": from.key_id, "to": to}),
        );
        self.public_keys()
    }
}

/// A key made from a given seed, for the fixtures an offline verifier reads (never a real server's).
#[cfg(test)]
pub(crate) fn install_seeded(base: &Path, seed: [u8; 32]) -> std::io::Result<()> {
    let rec = Record {
        v: 1,
        keys: vec![entry_of(seed)?],
    };
    paths::write_private(&path(base), &serde_json::to_vec_pretty(&rec)?)
}
