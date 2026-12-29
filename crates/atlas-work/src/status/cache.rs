//! What git says of two commits never changes, so it is kept by their two ids in the repository's `.git`, for as
//! long as both are still heads.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::run::Git;

/// One kind of answer.
#[derive(Default)]
pub(super) struct Kept<V> {
    old: HashMap<String, V>,
    used: HashMap<String, V>,
    added: bool,
}

impl<V: Clone> Kept<V> {
    fn from(old: HashMap<String, V>) -> Self {
        Self {
            old,
            used: HashMap::new(),
            added: false,
        }
    }

    pub fn get(&mut self, a: &str, b: &str) -> Option<V> {
        let key = format!("{a} {b}");
        if let Some(v) = self.old.remove(&key) {
            self.used.insert(key.clone(), v);
        }
        self.used.get(&key).cloned()
    }

    pub fn add(&mut self, a: &str, b: &str, value: V) {
        self.used.insert(format!("{a} {b}"), value);
        self.added = true;
    }

    /// What to store: every answer about two commits that are still heads. Says whether the file has to change.
    fn keep(mut self, heads: &HashSet<&str>) -> (HashMap<String, V>, bool) {
        let live = |key: &String| key.split(' ').all(|id| heads.contains(id));
        let before = self.old.len() + self.used.len();
        self.old.retain(|k, _| live(k));
        self.used.retain(|k, _| live(k));
        self.used.extend(self.old);
        let changed = self.added || self.used.len() != before;
        (self.used, changed)
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Stored<B> {
    base: HashMap<String, B>,
    pairs: HashMap<String, Vec<String>>,
    landed: HashSet<String>,
}

#[derive(Serialize)]
struct Storing<'a, B> {
    base: &'a HashMap<String, B>,
    pairs: &'a HashMap<String, Vec<String>>,
    landed: &'a HashSet<String>,
}

pub(super) struct Cache<B> {
    file: Option<PathBuf>,
    /// By base commit and head. Shared by the worktrees read at once.
    pub base: Mutex<Kept<B>>,
    /// The files two heads conflict in.
    pub pairs: Kept<Vec<String>>,
    /// Heads a merged pull request contains: once true, always.
    pub landed: HashSet<String>,
    stored_landed: usize,
}

impl<B: Clone + Default + Serialize + DeserializeOwned> Cache<B> {
    pub async fn read(git: &Git, repo: &Path) -> Self {
        let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let file = git
            .ok(repo, &args)
            .await
            .ok()
            .map(|d| Path::new(d.trim()).join("atlas-status-cache.json"));
        // Unreadable or half-written is only a cold cache.
        let stored: Stored<B> = file
            .as_deref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            file,
            base: Mutex::new(Kept::from(stored.base)),
            pairs: Kept::from(stored.pairs),
            stored_landed: stored.landed.len(),
            landed: stored.landed,
        }
    }

    pub fn write(self, heads: &HashSet<&str>) {
        let (Some(file), Ok(base)) = (self.file, self.base.into_inner()) else {
            return;
        };
        let (base, base_changed) = base.keep(heads);
        let (pairs, pairs_changed) = self.pairs.keep(heads);
        let mut landed = self.landed;
        landed.retain(|id| heads.contains(id.as_str()));
        if !base_changed && !pairs_changed && landed.len() == self.stored_landed {
            return;
        }
        let storing = Storing {
            base: &base,
            pairs: &pairs,
            landed: &landed,
        };
        if let Ok(bytes) = serde_json::to_vec(&storing) {
            // A cache that cannot be saved costs time next run, nothing else.
            let _ = atlas_core::fs::write_atomic(&file, &bytes, atlas_core::fs::Mode::Default);
        }
    }
}
