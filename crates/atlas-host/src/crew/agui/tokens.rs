//! The credentials of the outbound AG-UI endpoint (R10, #707): tokens the owner mints on the desktop, each with its
//! scopes and the crewmates it may reach, stored hashed in a file of their own (`<crew>/agui/tokens.json`, 0600).
//!
//! * A token is 32 random bytes, shown once at creation (`atlas_agui_<hex>`); hostd keeps its SHA-256 and the first
//!   characters (the `prefix` the lists and the audit name it by). The compare is constant time.
//! * Scopes: `read` (watch a run) and `act` (start a run, answer a `choose` or `input` card; implies `read`). There is
//!   no `approve`: approvals never reach AG-UI as anything but a state.
//! * `trusted`: a run started with the token is the owner's own automation (`Origin::Automatic`); without it, text
//!   from outside (`no_auto`: every call held, the same as a stranger's).
//! * Revoking is immediate: the open streams of the token end at their next event or keep-alive.

use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::paths;

pub(crate) const PREFIX: &str = "atlas_agui_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    Read,
    Act,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Token {
    pub id: String,
    pub name: String,
    /// SHA-256 of the token, hex.
    pub hash: String,
    /// The first characters of the token: what a list and the audit call it.
    pub prefix: String,
    pub scopes: Vec<Scope>,
    /// Crewmate ids, or `["*"]`.
    pub crewmates: Vec<String>,
    #[serde(default)]
    pub trusted: bool,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<u64>,
    #[serde(default)]
    pub revoked: bool,
}

impl Token {
    pub(crate) fn allows(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope) || (scope == Scope::Read && self.scopes.contains(&Scope::Act))
    }

    pub(crate) fn reaches(&self, crewmate_id: &str) -> bool {
        self.crewmates.iter().any(|c| c == "*" || c == crewmate_id)
    }

    /// The token as a list shows it: never its hash.
    pub(crate) fn public(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "prefix": self.prefix, "scopes": self.scopes,
            "crewmates": self.crewmates, "trusted": self.trusted, "created_at": self.created_at,
            "expires_at": self.expires_at, "last_used": self.last_used, "revoked": self.revoked,
        })
    }
}

/// Why a presented token is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// None, malformed or unknown.
    Unknown,
    Revoked,
    Expired,
}

pub(crate) struct Tokens {
    path: PathBuf,
    list: Mutex<Vec<Token>>,
    persisted_use: Mutex<u64>,
}

fn hash_of(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

impl Tokens {
    pub(crate) fn load(dir: &Path) -> Self {
        let path = dir.join("tokens.json");
        let list = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Token>>(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            list: Mutex::new(list),
            persisted_use: Mutex::new(0),
        }
    }

    fn save(&self, list: &[Token]) -> std::io::Result<()> {
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let data = serde_json::to_vec_pretty(list)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        paths::write_private(&self.path, &data)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.lock().iter().all(|t| t.revoked)
    }

    /// Mint a token. Returns it and the secret, which is not stored and never shown again.
    pub(crate) fn create(
        &self,
        name: &str,
        scopes: Vec<Scope>,
        crewmates: Vec<String>,
        trusted: bool,
        expires_at: Option<u64>,
        now: u64,
    ) -> Result<(Token, String), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err("name must be 1 to 80 characters".into());
        }
        if scopes.is_empty() {
            return Err("a token needs at least one scope (read, act)".into());
        }
        if crewmates.is_empty() {
            return Err("a token names the crewmates it reaches, or *".into());
        }
        let secret = format!(
            "{PREFIX}{}",
            paths::random_hex(32).map_err(|e| e.to_string())?
        );
        let token = Token {
            id: paths::new_id(),
            name: name.to_string(),
            hash: hash_of(&secret),
            prefix: secret.chars().take(PREFIX.len() + 6).collect(),
            scopes,
            crewmates,
            trusted,
            created_at: now,
            expires_at,
            last_used: None,
            revoked: false,
        };
        let mut list = self.list.lock();
        list.push(token.clone());
        self.save(&list).map_err(|e| format!("tokens.json: {e}"))?;
        Ok((token, secret))
    }

    /// Revoke a token by id. `false`: there is none.
    pub(crate) fn revoke(&self, id: &str) -> Result<bool, String> {
        let mut list = self.list.lock();
        let Some(t) = list.iter_mut().find(|t| t.id == id) else {
            return Ok(false);
        };
        t.revoked = true;
        self.save(&list).map_err(|e| format!("tokens.json: {e}"))?;
        Ok(true)
    }

    /// The token a presented secret is, if it is a live one.
    pub(crate) fn authenticate(&self, presented: &str, now: u64) -> Result<Token, Refused> {
        if !presented.starts_with(PREFIX) {
            return Err(Refused::Unknown);
        }
        let want = hash_of(presented);
        let mut list = self.list.lock();
        // Every token is compared: how long it takes says nothing of which one was close.
        let mut found = None;
        for (i, t) in list.iter().enumerate() {
            if crate::crew::store::constant_time_eq(t.hash.as_bytes(), want.as_bytes()) {
                found = Some(i);
            }
        }
        let i = found.ok_or(Refused::Unknown)?;
        if list[i].revoked {
            return Err(Refused::Revoked);
        }
        if list[i].expires_at.is_some_and(|e| e <= now) {
            return Err(Refused::Expired);
        }
        list[i].last_used = Some(now);
        let t = list[i].clone();
        let mut last = self.persisted_use.lock();
        if now >= *last + 60 {
            *last = now;
            let _ = self.save(&list);
        }
        Ok(t)
    }

    /// Whether the token still opens anything: an open stream asks between events.
    pub(crate) fn live(&self, id: &str, now: u64) -> bool {
        self.list
            .lock()
            .iter()
            .find(|t| t.id == id)
            .is_some_and(|t| !t.revoked && t.expires_at.is_none_or(|e| e > now))
    }

    pub(crate) fn public(&self) -> Vec<Value> {
        self.list.lock().iter().map(Token::public).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Tokens) {
        let d = tempfile::tempdir().unwrap();
        let t = Tokens::load(d.path());
        (d, t)
    }

    #[test]
    fn a_token_is_shown_once_stored_hashed_and_found_by_its_secret_only() {
        let (d, t) = store();
        let (tok, secret) = t
            .create(
                "dash",
                vec![Scope::Read],
                vec!["*".into()],
                false,
                None,
                100,
            )
            .unwrap();
        assert!(secret.starts_with(PREFIX) && secret.len() > 40);
        let file = std::fs::read_to_string(d.path().join("tokens.json")).unwrap();
        assert!(!file.contains(&secret), "the secret is never stored");
        assert!(file.contains(&tok.hash));
        assert_eq!(t.authenticate(&secret, 101).unwrap().id, tok.id);
        assert_eq!(
            t.authenticate("atlas_agui_nope", 101),
            Err(Refused::Unknown)
        );
        assert_eq!(t.authenticate("", 101), Err(Refused::Unknown));
        // What a list shows never carries the hash.
        assert!(!t.public()[0].to_string().contains(&tok.hash));
        // The file is the owner's alone.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(d.path().join("tokens.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn revoking_and_expiry_refuse_at_once_and_survive_a_reload() {
        let (d, t) = store();
        let (a, sa) = t
            .create("a", vec![Scope::Act], vec!["c1".into()], true, None, 0)
            .unwrap();
        let (_, sb) = t
            .create("b", vec![Scope::Read], vec!["*".into()], false, Some(50), 0)
            .unwrap();
        assert!(t.live(&a.id, 10));
        assert!(t.revoke(&a.id).unwrap());
        assert!(!t.revoke("missing").unwrap());
        assert_eq!(t.authenticate(&sa, 10), Err(Refused::Revoked));
        assert!(!t.live(&a.id, 10));
        assert_eq!(t.authenticate(&sb, 49).map(|x| x.name), Ok("b".to_string()));
        assert_eq!(t.authenticate(&sb, 50), Err(Refused::Expired));
        let again = Tokens::load(d.path());
        assert_eq!(again.authenticate(&sa, 10), Err(Refused::Revoked));
        assert!(again.is_empty() || !again.public().is_empty());
    }

    #[test]
    fn scopes_and_crewmates_bound_what_a_token_opens() {
        let (_d, t) = store();
        let (act, _) = t
            .create("x", vec![Scope::Act], vec!["c1".into()], false, None, 0)
            .unwrap();
        assert!(
            act.allows(Scope::Read) && act.allows(Scope::Act),
            "act implies read"
        );
        assert!(act.reaches("c1") && !act.reaches("c2"));
        let (read, _) = t
            .create("y", vec![Scope::Read], vec!["*".into()], false, None, 0)
            .unwrap();
        assert!(read.allows(Scope::Read) && !read.allows(Scope::Act));
        assert!(read.reaches("anything"));
        assert!(
            t.create("", vec![Scope::Read], vec!["*".into()], false, None, 0)
                .is_err()
        );
        assert!(
            t.create("z", vec![], vec!["*".into()], false, None, 0)
                .is_err()
        );
        assert!(
            t.create("z", vec![Scope::Read], vec![], false, None, 0)
                .is_err()
        );
    }
}
