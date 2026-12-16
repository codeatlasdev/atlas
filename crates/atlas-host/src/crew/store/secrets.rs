//! A crewmate's and a group's secrets on disk (R8, #705). Three files per owner, all 0600, written only by hostd:
//!
//! ```text
//! secrets.json       {NAME: value}   `env` secrets: put in the agent's environment (what every secret was before R8)
//! vault.json         {NAME: value}   `lease` secrets and every revoked one: handed out one read at a time (`crew::secrets`)
//! secret-meta.json   {NAME: Meta}    description, revoked, allow_print, created_at: never a value
//! ```
//!
//! The split is what makes a rollback fail closed: a hostd from before R8 reads `secrets.json` and nothing else, so a
//! secret that lives in the vault is neither delivered, nor listed, nor leaked by it. A name in both files reads as
//! `env` (what a rolled-back hostd's `crewmate_secret_set` would have written last). Revoking an `env` secret moves its
//! value to the vault, so a revoke survives a rollback too.
//!
//! These are the only readers of the files. Hostd's own uses go through [`CrewStore::secret_value`] and the lease path
//! through [`CrewStore::lookup_secret`]; a test (`crew::tests::secrets`) fails when any other code in `crew/` reads one.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::group_config::{MAX_SECRET_VALUE, MAX_SECRETS, valid_secret_name};
use super::groups::{GroupError, valid_id};
use super::{CrewStore, now_s};
use crate::paths::{self, Loaded};

pub const ENV_FILE: &str = "secrets.json";
pub const VAULT_FILE: &str = "vault.json";
pub const META_FILE: &str = "secret-meta.json";

/// Characters of a secret's description (the owner's words about what it is for).
pub const MAX_DESCRIPTION: usize = 200;

/// One writer at a time for every secret file of the server: writes are rare, and a move between two files must not
/// interleave with another.
static WRITE: Mutex<()> = Mutex::new(());

/// How a secret reaches the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// Handed out one read at a time, for the task, and audited (`crew::secrets`). The default for a secret set after R8.
    Lease,
    /// In the agent's environment for the whole turn, as before R8.
    Env,
}

impl Delivery {
    pub fn as_str(self) -> &'static str {
        match self {
            Delivery::Lease => "lease",
            Delivery::Env => "env",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "lease" => Some(Delivery::Lease),
            "env" => Some(Delivery::Env),
            _ => None,
        }
    }
}

/// Whose secrets: one crewmate's own, or a group's (every member gets them unless it has one of the same name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    Crewmate(String),
    Group(String),
}

impl Owner {
    pub fn scope(&self) -> &'static str {
        match self {
            Owner::Crewmate(_) => "crewmate",
            Owner::Group(_) => "group",
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Owner::Crewmate(id) | Owner::Group(id) => id,
        }
    }
}

/// What the owner said about a secret. Never a value. Unknown keys survive a rewrite.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Refused on every read; the value stays (in the vault) for the owner to restore or delete.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub revoked: bool,
    /// The owner lets the agent print the value (`atlas crew secret get`): by default it can only hand it to a process.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_print: bool,
    #[serde(default)]
    pub created_at: u64,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// One secret as a client lists it: never the value.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub name: String,
    pub owner: &'static str,
    pub delivery: Delivery,
    pub meta: Meta,
}

/// What a write says. `None` keeps what the secret had (a new one starts empty, `lease`).
#[derive(Clone, Default)]
pub struct Put<'a> {
    pub value: &'a str,
    pub delivery: Option<Delivery>,
    pub description: Option<&'a str>,
    pub allow_print: Option<bool>,
}

impl std::fmt::Debug for Put<'_> {
    // Never prints the value.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Put")
            .field("delivery", &self.delivery)
            .field("description", &self.description)
            .field("allow_print", &self.allow_print)
            .finish_non_exhaustive()
    }
}

impl<'a> Put<'a> {
    pub fn env(value: &'a str) -> Self {
        Self {
            value,
            delivery: Some(Delivery::Env),
            ..Self::default()
        }
    }
}

/// What a revoke, a restore or a move did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The owner has no secret of that name.
    Unknown,
    /// It was in that state already.
    Same,
    Done,
}

/// A secret found for a crewmate, with where it was found.
#[derive(Clone, PartialEq, Eq)]
pub struct Found {
    pub value: String,
    pub owner: &'static str,
    pub delivery: Delivery,
    pub allow_print: bool,
}

impl std::fmt::Debug for Found {
    // Never prints the value.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Found")
            .field("owner", &self.owner)
            .field("delivery", &self.delivery)
            .finish_non_exhaustive()
    }
}

/// What a read of a name finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Unknown,
    /// The owner revoked it (the one nearest the crewmate: a member's revoked secret shadows its group's).
    Revoked,
    Found(Found),
}

/// A secret the crewmate may use, as its prompt and its `secrets` tool list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visible {
    pub name: String,
    pub delivery: Delivery,
    pub allow_print: bool,
    pub description: Option<String>,
}

#[derive(Default)]
struct Files {
    env: BTreeMap<String, String>,
    vault: BTreeMap<String, String>,
    meta: BTreeMap<String, Meta>,
}

impl Files {
    fn entry(&self, name: &str) -> Option<(Delivery, &str)> {
        if let Some(v) = self.env.get(name) {
            return Some((Delivery::Env, v));
        }
        self.vault.get(name).map(|v| (Delivery::Lease, v.as_str()))
    }

    fn names(&self) -> BTreeSet<&String> {
        self.env.keys().chain(self.vault.keys()).collect()
    }
}

fn invalid(field: &'static str, reason: impl Into<String>) -> GroupError {
    GroupError::Invalid {
        field,
        reason: reason.into(),
    }
}

fn unreadable(aside: &std::path::Path) -> GroupError {
    GroupError::Io(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "a secrets file is unreadable and was kept as {}; set the secrets again",
            aside.display()
        ),
    ))
}

/// Read the three files of an owner's directory. A file that cannot be parsed is set aside; `strict` makes that an
/// error (a write must not start from `{}`), otherwise the owner reads as having none of it (the run goes on without
/// them).
fn read_files(dir: &std::path::Path, owner_id: &str, strict: bool) -> Result<Files, GroupError> {
    let mut files = Files::default();
    macro_rules! read {
        ($file:expr, $into:expr) => {
            match paths::read_json_or_aside(&dir.join($file)) {
                Ok(Loaded::Ok(m)) => $into = m,
                Ok(Loaded::Missing) => {}
                Ok(Loaded::Corrupt(aside)) if strict => return Err(unreadable(&aside)),
                Ok(Loaded::Corrupt(_)) => {}
                Err(e) if strict => return Err(e.into()),
                Err(e) => {
                    // i18n-ignore: log
                    eprintln!("atlas crew: cannot read {} of {owner_id}: {e}", $file);
                }
            }
        };
    }
    read!(ENV_FILE, files.env);
    read!(VAULT_FILE, files.vault);
    read!(META_FILE, files.meta);
    Ok(files)
}

/// The value of the crewmate's own secret `name`, from its folder `dir` (`<store>/crew/<id>/`): the credential hostd
/// itself sends for an engine with no process (the `agui` engine's `auth.secret`). Never its group's, and not a revoked
/// one; either delivery, since hostd is the reader and no agent gets it.
pub(crate) fn own_secret_in(dir: &std::path::Path, name: &str) -> Option<String> {
    let files = read_files(dir, "", false).ok()?;
    if files.meta.get(name).is_some_and(|m| m.revoked) {
        return None;
    }
    files
        .entry(name)
        .map(|(_, v)| v.to_string())
        .filter(|v| !v.is_empty())
}

impl CrewStore {
    fn secrets_dir(&self, owner: &Owner) -> Result<PathBuf, GroupError> {
        match owner {
            Owner::Crewmate(id) => {
                if !valid_id(id) {
                    return Err(GroupError::NoCrewmate(id.clone()));
                }
                Ok(self.crewmate_dir(id))
            }
            Owner::Group(id) => {
                if !valid_id(id) {
                    return Err(GroupError::NotFound(id.clone()));
                }
                Ok(self.groups_dir().join(id))
            }
        }
    }

    /// `<crewmate dir>/secrets.json`: the `env` secrets, 0600, never returned in any reply.
    pub fn secrets_path(&self, id: &str) -> PathBuf {
        self.crewmate_dir(id).join(ENV_FILE)
    }

    /// Read the three files. A file that cannot be parsed is set aside; `strict` makes that an error (a write must not
    /// start from `{}`), otherwise the owner reads as having none of it (the run goes on without them).
    fn load_secrets(&self, owner: &Owner, strict: bool) -> Result<Files, GroupError> {
        read_files(&self.secrets_dir(owner)?, owner.id(), strict)
    }

    fn lenient(&self, owner: &Owner) -> Files {
        self.load_secrets(owner, false).unwrap_or_default()
    }

    /// Write one of the three files (removed when it would be empty), atomically, 0600.
    fn save_secrets<T: Serialize>(
        &self,
        owner: &Owner,
        file: &str,
        map: &BTreeMap<String, T>,
    ) -> Result<(), GroupError> {
        let dir = self.secrets_dir(owner)?;
        let path = dir.join(file);
        if map.is_empty() {
            // tree-access: the crew store's own crew/<id>/ or groups/<id>/ secrets file (`secrets_dir` checked the owner)
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        let data = serde_json::to_vec(map).map_err(|e| GroupError::Io(io::Error::other(e)))?;
        // A deleted crewmate's directory does not come back, and a group's is made.
        match owner {
            Owner::Crewmate(id) => {
                self.writable_dir(id)?;
            }
            // tree-access: the crew store's own groups/<id>/ (the id was found in the store's group listing)
            Owner::Group(_) => std::fs::create_dir_all(&dir)?,
        }
        paths::write_private(&path, &data)?;
        Ok(())
    }

    /// Check that the group exists, for a write. A crewmate's is checked by the write itself (`writable_dir` refuses a
    /// deleted one) and by the command that names it.
    fn check_owner(&self, owner: &Owner) -> Result<(), GroupError> {
        match owner {
            Owner::Crewmate(_) => Ok(()),
            Owner::Group(id) => self.load_group(id).map(|_| ()),
        }
    }

    /// Add or replace one secret. A new one is `lease` unless `put` says `env`; one that exists keeps its delivery
    /// unless `put` changes it. Setting a value clears a revoke (the owner rotated it at the provider).
    pub fn put_secret(&self, owner: &Owner, key: &str, put: &Put<'_>) -> Result<(), GroupError> {
        valid_secret_name(key)?;
        if put.value.is_empty() || put.value.len() > MAX_SECRET_VALUE {
            return Err(invalid(
                "value",
                format!("must be 1 to {MAX_SECRET_VALUE} bytes"),
            ));
        }
        if let Some(d) = put.description
            && (d.chars().count() > MAX_DESCRIPTION || d.chars().any(char::is_control))
        {
            return Err(invalid(
                "description",
                format!("must be at most {MAX_DESCRIPTION} characters, one line"),
            ));
        }
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        self.check_owner(owner)?;
        let mut files = self.load_secrets(owner, true)?;
        let existing = files.entry(key).map(|(d, _)| d);
        if existing.is_none() && files.names().len() >= MAX_SECRETS {
            return Err(invalid(
                "key",
                format!("{} hold at most {MAX_SECRETS} secrets", owner.scope()),
            ));
        }
        let delivery = put.delivery.or(existing).unwrap_or(Delivery::Lease);
        // The destination first: a crash between the two writes leaves the name in both files, which reads as `env`.
        let (value, other) = (put.value.to_string(), delivery);
        match other {
            Delivery::Env => {
                files.env.insert(key.to_string(), value);
                self.save_secrets(owner, ENV_FILE, &files.env)?;
                if files.vault.remove(key).is_some() {
                    self.save_secrets(owner, VAULT_FILE, &files.vault)?;
                }
            }
            Delivery::Lease => {
                files.vault.insert(key.to_string(), value);
                self.save_secrets(owner, VAULT_FILE, &files.vault)?;
                if files.env.remove(key).is_some() {
                    self.save_secrets(owner, ENV_FILE, &files.env)?;
                }
            }
        }
        let meta = files.meta.entry(key.to_string()).or_default();
        if meta.created_at == 0 {
            meta.created_at = now_s();
        }
        meta.revoked = false;
        if let Some(d) = put.description {
            meta.description = (!d.trim().is_empty()).then(|| d.trim().to_string());
        }
        if let Some(p) = put.allow_print {
            meta.allow_print = p;
        }
        self.save_secrets(owner, META_FILE, &files.meta)
    }

    /// An `env` secret, the way every secret was stored before R8: for a test or a scenario that needs a secret in the
    /// agent's environment.
    pub fn set_secret(&self, id: &str, key: &str, value: &str) -> io::Result<()> {
        self.put_secret(&Owner::Crewmate(id.to_string()), key, &Put::env(value))
            .map_err(|e| match e {
                GroupError::Io(e) => e,
                e => io::Error::other(e.to_string()),
            })
    }

    /// Remove one secret; `false` when the owner had none of that name.
    pub fn delete_secret(&self, owner: &Owner, key: &str) -> Result<bool, GroupError> {
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        self.check_owner(owner)?;
        let mut files = self.load_secrets(owner, true)?;
        let had = files.env.remove(key).is_some() | files.vault.remove(key).is_some();
        files.meta.remove(key);
        if had {
            self.save_secrets(owner, ENV_FILE, &files.env)?;
            self.save_secrets(owner, VAULT_FILE, &files.vault)?;
            self.save_secrets(owner, META_FILE, &files.meta)?;
        }
        Ok(had)
    }

    /// Revoke: every later read is refused, the value stays for the owner. An `env` secret moves to the vault first, so
    /// a hostd rolled back to before R8 does not deliver it either.
    pub fn revoke_secret(&self, owner: &Owner, key: &str) -> Result<Change, GroupError> {
        self.set_revoked(owner, key, true)
    }

    /// Undo [`CrewStore::revoke_secret`]. The value stays where it is (the vault): moving it back to `env` is
    /// [`CrewStore::set_secret_delivery`].
    pub fn restore_secret(&self, owner: &Owner, key: &str) -> Result<Change, GroupError> {
        self.set_revoked(owner, key, false)
    }

    fn set_revoked(&self, owner: &Owner, key: &str, revoked: bool) -> Result<Change, GroupError> {
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        self.check_owner(owner)?;
        let mut files = self.load_secrets(owner, true)?;
        let Some((delivery, value)) = files.entry(key).map(|(d, v)| (d, v.to_string())) else {
            return Ok(Change::Unknown);
        };
        let meta = files.meta.entry(key.to_string()).or_default();
        if meta.revoked == revoked {
            return Ok(Change::Same);
        }
        meta.revoked = revoked;
        if meta.created_at == 0 {
            meta.created_at = now_s();
        }
        if revoked && delivery == Delivery::Env {
            files.vault.insert(key.to_string(), value);
            self.save_secrets(owner, VAULT_FILE, &files.vault)?;
            files.env.remove(key);
            self.save_secrets(owner, ENV_FILE, &files.env)?;
        }
        self.save_secrets(owner, META_FILE, &files.meta)?;
        Ok(Change::Done)
    }

    /// Move a secret to the other delivery. A revoked one stays revoked (its value is in the vault either way).
    pub fn set_secret_delivery(
        &self,
        owner: &Owner,
        key: &str,
        delivery: Delivery,
    ) -> Result<Change, GroupError> {
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        self.check_owner(owner)?;
        let mut files = self.load_secrets(owner, true)?;
        let Some((now, value)) = files.entry(key).map(|(d, v)| (d, v.to_string())) else {
            return Ok(Change::Unknown);
        };
        // A revoked secret stays in the vault: moving it to `env` would deliver it.
        if now == delivery || files.meta.get(key).is_some_and(|m| m.revoked) {
            return Ok(Change::Same);
        }
        match delivery {
            Delivery::Env => {
                files.env.insert(key.to_string(), value);
                self.save_secrets(owner, ENV_FILE, &files.env)?;
                files.vault.remove(key);
                self.save_secrets(owner, VAULT_FILE, &files.vault)?;
            }
            Delivery::Lease => {
                files.vault.insert(key.to_string(), value);
                self.save_secrets(owner, VAULT_FILE, &files.vault)?;
                files.env.remove(key);
                self.save_secrets(owner, ENV_FILE, &files.env)?;
            }
        }
        Ok(Change::Done)
    }

    /// Every secret of the owner, sorted by name: names and state, never a value.
    pub fn list_secrets(&self, owner: &Owner) -> Vec<Info> {
        let files = self.lenient(owner);
        files
            .names()
            .into_iter()
            .filter_map(|name| {
                let (delivery, _) = files.entry(name)?;
                Some(Info {
                    name: name.clone(),
                    owner: owner.scope(),
                    delivery,
                    meta: files.meta.get(name).cloned().unwrap_or_default(),
                })
            })
            .collect()
    }

    /// The id of the group whose secrets the crewmate also gets.
    pub fn group_id_of(&self, id: &str) -> Option<String> {
        self.membership(id)
    }

    fn group_owner(&self, id: &str) -> Option<Owner> {
        self.membership(id).map(Owner::Group)
    }

    /// The secrets the crewmate's agent gets in its environment (never expose to callers): its group's `env` secrets,
    /// then its own on top. A name the crewmate has itself, in either file, shadows the group's; a revoked one is
    /// delivered by nobody.
    pub fn secret_env(&self, id: &str) -> BTreeMap<String, String> {
        let own = self.lenient(&Owner::Crewmate(id.to_string()));
        let mut env = BTreeMap::new();
        if let Some(group) = self.group_owner(id) {
            let g = self.lenient(&group);
            for (k, v) in g.env {
                let shadowed = own.entry(&k).is_some();
                if !shadowed && !g.meta.get(&k).is_some_and(|m| m.revoked) {
                    env.insert(k, v);
                }
            }
        }
        for (k, v) in own.env {
            if !own.meta.get(&k).is_some_and(|m| m.revoked) {
                env.insert(k, v);
            }
        }
        env
    }

    /// The names of the secrets [`Store::secret_env`] puts in the crewmate's environment, never their values: the sign-in
    /// gate asks whether the crewmate brings an engine key of its own (`engine_login::gate`).
    pub fn secret_env_names(&self, id: &str) -> Vec<String> {
        // The same delivery rule as `secret_env` (own over the group's, a revoked one by nobody), keeping the names only.
        let own = self.lenient(&Owner::Crewmate(id.to_string()));
        let live = |f: &Files, k: &String| !f.meta.get(k).is_some_and(|m| m.revoked);
        let mut names: BTreeSet<String> =
            own.env.keys().filter(|k| live(&own, k)).cloned().collect();
        if let Some(group) = self.group_owner(id) {
            let g = self.lenient(&group);
            names.extend(
                g.env
                    .keys()
                    .filter(|k| own.entry(k).is_none() && live(&g, k))
                    .cloned(),
            );
        }
        names.into_iter().collect()
    }

    /// A group's `env` secrets (a test reads what a member would get from it).
    #[cfg(test)]
    pub fn group_secret_env(&self, id: &str) -> BTreeMap<String, String> {
        self.lenient(&Owner::Group(id.to_string())).env
    }

    /// What a read of `name` finds for the crewmate: its own secret, else its group's.
    pub fn lookup_secret(&self, id: &str, name: &str) -> Lookup {
        let owners = std::iter::once(Owner::Crewmate(id.to_string())).chain(self.group_owner(id));
        for owner in owners {
            let files = self.lenient(&owner);
            if let Some((delivery, value)) = files.entry(name) {
                let meta = files.meta.get(name).cloned().unwrap_or_default();
                return if meta.revoked {
                    Lookup::Revoked
                } else {
                    Lookup::Found(Found {
                        value: value.to_string(),
                        owner: owner.scope(),
                        delivery,
                        allow_print: meta.allow_print,
                    })
                };
            }
        }
        Lookup::Unknown
    }

    /// Whether the crewmate can lease `name` now (its own or its group's, not revoked). Says nothing of the value: what
    /// an external MCP server's definition is checked against (`capability::missing_secrets`).
    pub fn can_lease_secret(&self, id: &str, name: &str) -> bool {
        matches!(self.lookup_secret(id, name), Lookup::Found(_))
    }

    /// The value hostd itself uses for the crewmate (a checkout's own `GITHUB_TOKEN`, the voice key). Not a lease.
    pub fn secret_value(&self, id: &str, name: &str) -> Option<String> {
        match self.lookup_secret(id, name) {
            Lookup::Found(f) => Some(f.value),
            _ => None,
        }
    }

    /// Every value the crewmate's outputs must not carry: its own and its group's, in both files, revoked ones too (a
    /// revoked value is still one an agent may have seen).
    pub fn secret_values(&self, id: &str) -> Vec<(String, String)> {
        let owners = std::iter::once(Owner::Crewmate(id.to_string())).chain(self.group_owner(id));
        let mut out = Vec::new();
        for owner in owners {
            let f = self.lenient(&owner);
            out.extend(f.env.into_iter().chain(f.vault));
        }
        out
    }

    /// The secrets the crewmate may use, by name (its own over its group's, revoked ones left out).
    pub fn visible_secrets(&self, id: &str) -> Vec<Visible> {
        let mut by_name: BTreeMap<String, Visible> = BTreeMap::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let owners = std::iter::once(Owner::Crewmate(id.to_string())).chain(self.group_owner(id));
        for owner in owners {
            for info in self.list_secrets(&owner) {
                // The nearest owner decides: a name seen already is shadowed, revoked or not.
                if !seen.insert(info.name.clone()) || info.meta.revoked {
                    continue;
                }
                by_name.insert(
                    info.name.clone(),
                    Visible {
                        name: info.name,
                        delivery: info.delivery,
                        allow_print: info.meta.allow_print,
                        description: info.meta.description,
                    },
                );
            }
        }
        by_name.into_values().collect()
    }
}
