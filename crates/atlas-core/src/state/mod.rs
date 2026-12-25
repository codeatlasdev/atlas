//! The one way Atlas keeps a JSON state file that more than one writer edits (`projects.json`, `workspace.json`).
//!
//! - every write holds `<file>.lock` and replaces the file whole ([`crate::fs::write_atomic`]);
//! - a writer never loses another's confirmed change: a short edit reads and writes under the lock ([`update`]), and a
//!   document held for long ([`Held`], the app's workspace) is compared with the file on every save and merged when the
//!   file moved on ([`merge`]). The revision is the file's own content, so a writer of an older Atlas counts too;
//! - unknown fields stay: documents are JSON values, and typed views are merged back ([`merge`]);
//! - a file written by a newer Atlas is never changed; one that cannot be read is set aside, never overwritten;
//! - what the [`Spec`]'s pure `repair` changes is written back once, with a copy of the old bytes and a line in
//!   `state.log` beside the file.

pub mod projects;
pub mod workspace;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

/// How long a write waits for `<file>.lock`. A holder keeps it for milliseconds; longer means it is stuck, which is an
/// error, never a silent overwrite.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// Copies of a file from before its repairs; older ones are removed. An unreadable file's copy is never removed.
const KEPT_REPAIRS: usize = 3;
/// `state.log` past this size becomes `state.log.1`, replacing the one before.
const LOG_CAP: u64 = 64 * 1024;

/// What one repair changed. `code` is stable (`atlas doctor --data --json`); `id` names what it was done to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fix {
    pub code: &'static str,
    pub id: String,
}

impl Fix {
    pub fn new(code: &'static str, id: impl Into<String>) -> Self {
        Self {
            code,
            id: id.into(),
        }
    }
}

/// Why a parsed file is not a document this Atlas may work on.
#[derive(Debug, PartialEq, Eq)]
pub enum Unusable {
    /// Not this kind of document: it is set aside.
    Unreadable(String),
    /// Written by a newer Atlas: it is left alone.
    Newer(u64),
}

/// One state file's rules.
pub struct Spec {
    /// Mend a parsed document in place and say what changed. Pure, and a second call changes nothing.
    pub repair: fn(&mut Value) -> Result<Vec<Fix>, Unusable>,
    /// The document of a file that does not exist.
    pub empty: fn() -> Value,
    /// Written indented (a file people read) or compact.
    pub pretty: bool,
}

#[derive(Debug)]
pub enum Error {
    Io(PathBuf, String),
    Unreadable(PathBuf, String),
    Newer(PathBuf, u64),
    Locked(PathBuf),
    /// The file could not be read and was moved to the second path: the change was not made.
    SetAside(PathBuf, PathBuf),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // i18n-ignore: log
        match self {
            Error::Io(p, e) | Error::Unreadable(p, e) => write!(f, "{}: {e}", p.display()),
            Error::Newer(p, v) => write!(
                f,
                "{}: written by a newer Atlas (version {v}); update Atlas",
                p.display()
            ),
            Error::SetAside(p, kept) => {
                write!(f, "{}: unreadable; kept as {}", p.display(), kept.display())
            }
            Error::Locked(p) => {
                write!(f, "{}: another Atlas process holds the lock", p.display())
            }
        }
    }
}

impl std::error::Error for Error {}

fn io(p: &Path, e: std::io::Error) -> Error {
    Error::Io(p.to_path_buf(), e.to_string())
}

/// What a file holds.
#[derive(Debug)]
pub struct Read {
    /// The bytes on disk; `None` when there is no file.
    pub bytes: Option<Vec<u8>>,
    /// The repaired document ([`Spec::empty`] when there is no file).
    pub doc: Value,
    pub fixes: Vec<Fix>,
}

/// Read and repair in memory. Changes nothing on disk.
pub fn read(path: &Path, spec: &Spec) -> Result<Read, Error> {
    let bytes = match crate::fs::read_replaced(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Read {
                bytes: None,
                doc: (spec.empty)(),
                fixes: Vec::new(),
            });
        }
        Err(e) => return Err(io(path, e)),
    };
    let mut doc: Value = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Unreadable(path.to_path_buf(), e.to_string()))?;
    let fixes = (spec.repair)(&mut doc).map_err(|u| match u {
        Unusable::Unreadable(why) => Error::Unreadable(path.to_path_buf(), why),
        Unusable::Newer(v) => Error::Newer(path.to_path_buf(), v),
    })?;
    Ok(Read {
        bytes: Some(bytes),
        doc,
        fixes,
    })
}

/// The exclusive lock of `path`, released when dropped (or when the process dies).
fn lock(path: &Path) -> Result<std::fs::File, Error> {
    let lock = sibling(path, ".lock");
    if let Some(dir) = lock.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    }
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock)
        .map_err(|e| io(&lock, e))?;
    let start = std::time::Instant::now();
    while !crate::sys::try_lock(&f).map_err(|e| io(&lock, e))? {
        if start.elapsed() > LOCK_WAIT {
            return Err(Error::Locked(path.to_path_buf()));
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Ok(f)
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// A free `<name>.<tag>-<unix_ms>` beside `path`.
fn kept_name(path: &Path, tag: &str) -> PathBuf {
    let mut ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    loop {
        let p = sibling(path, &format!(".{tag}-{ms}"));
        if !p.exists() {
            return p;
        }
        ms += 1;
    }
}

/// Move `path` to `<name>.corrupt-<unix_ms>` beside it and return the new path. The bytes stay recoverable by hand;
/// the original path is free for a clean file.
pub fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let aside = kept_name(path, "corrupt");
    std::fs::rename(path, &aside)?;
    Ok(aside)
}

/// One line per event in `state.log` beside the file.
fn log(path: &Path, what: &str) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let line = format!("{} {name}: {what}\n", jiff::Timestamp::now());
    // i18n-ignore: log
    eprint!("atlas state: {line}");
    let log = path.with_file_name("state.log");
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > LOG_CAP) {
        // A rename that fails leaves the log to grow until one works; the line is still written.
        let _ = std::fs::rename(&log, path.with_file_name("state.log.1"));
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .and_then(|mut f| f.write_all(line.as_bytes()));
    if let Err(e) = written {
        // i18n-ignore: log
        eprintln!("atlas state: cannot write state.log: {e}");
    }
}

fn describe(fixes: &[Fix]) -> String {
    fixes
        .iter()
        .map(|f| format!("{} {}", f.code, f.id))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Before repairs are written over the old content: keep a copy of it and log them.
fn keep_copy(path: &Path, bytes: &[u8], fixes: &[Fix]) -> Result<PathBuf, Error> {
    let copy = kept_name(path, "repaired");
    crate::fs::write_atomic(&copy, bytes, crate::fs::Mode::Default).map_err(|e| io(&copy, e))?;
    log(
        path,
        &format!(
            "repaired: {} (the old file is {})",
            describe(fixes),
            copy.display()
        ),
    );
    let old: Vec<PathBuf> = copies(path, &["repaired"]);
    for p in &old[..old.len().saturating_sub(KEPT_REPAIRS)] {
        let _ = std::fs::remove_file(p);
    }
    Ok(copy)
}

fn encode(spec: &Spec, doc: &Value) -> Vec<u8> {
    let text = if spec.pretty {
        serde_json::to_vec_pretty(doc)
    } else {
        serde_json::to_vec(doc)
    };
    text.unwrap_or_default() // a `Value` always serializes
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    crate::fs::write_atomic(path, bytes, crate::fs::Mode::Default).map_err(|e| io(path, e))
}

/// The file as it is now, with the lock held: unreadable bytes are set aside, so the caller starts from
/// [`Spec::empty`].
fn read_or_set_aside(path: &Path, spec: &Spec) -> Result<(Read, Option<PathBuf>), Error> {
    match read(path, spec) {
        Ok(r) => Ok((r, None)),
        Err(Error::Unreadable(_, why)) => {
            let aside = set_aside(path).map_err(|e| io(path, e))?;
            log(
                path,
                &format!("unreadable ({why}); kept as {}", aside.display()),
            );
            let empty = Read {
                bytes: None,
                doc: (spec.empty)(),
                fixes: Vec::new(),
            };
            Ok((empty, Some(aside)))
        }
        Err(e) => Err(e),
    }
}

/// A document after [`load`].
#[derive(Debug)]
pub struct Loaded {
    pub doc: Value,
    /// The file could not be read and is now here.
    pub set_aside: Option<PathBuf>,
}

/// [`read`], and make the file whole: repairs are written back (with a copy), an unreadable file is set aside. A healthy
/// or missing file is not touched and nothing is locked.
pub fn load(path: &Path, spec: &Spec) -> Result<Loaded, Error> {
    match read(path, spec) {
        Ok(r) if r.fixes.is_empty() => {
            return Ok(Loaded {
                doc: r.doc,
                set_aside: None,
            });
        }
        Ok(_) | Err(Error::Unreadable(..)) => {}
        Err(e) => return Err(e),
    }
    let _lock = lock(path)?;
    let (r, aside) = read_or_set_aside(path, spec)?;
    if let Some(bytes) = r.bytes.as_deref().filter(|_| !r.fixes.is_empty()) {
        keep_copy(path, bytes, &r.fixes)?;
        write(path, &encode(spec, &r.doc))?;
    }
    Ok(Loaded {
        doc: r.doc,
        set_aside: aside,
    })
}

/// One read-change-write under the lock. An error from `f` writes nothing; so does an `f` that changes nothing on a
/// healthy file.
pub fn update<T, E: From<Error>>(
    path: &Path,
    spec: &Spec,
    f: impl FnOnce(&mut Value) -> Result<T, E>,
) -> Result<T, E> {
    let _lock = lock(path)?;
    let (r, aside) = read_or_set_aside(path, spec)?;
    if let Some(aside) = aside {
        return Err(Error::SetAside(path.to_path_buf(), aside).into());
    }
    let mut doc = r.doc.clone();
    let out = f(&mut doc)?;
    let after = (spec.repair)(&mut doc).map_err(|u| {
        // i18n-ignore: log
        Error::Unreadable(path.to_path_buf(), format!("the edit broke it: {u:?}"))
    })?;
    if !after.is_empty() {
        log(path, &format!("repaired an edit: {}", describe(&after)));
    }
    if r.bytes.is_some() && r.fixes.is_empty() && doc == r.doc {
        return Ok(out);
    }
    if let Some(bytes) = r.bytes.as_deref().filter(|_| !r.fixes.is_empty()) {
        keep_copy(path, bytes, &r.fixes)?;
    }
    write(path, &encode(spec, &doc))?;
    Ok(out)
}

/// A document a process keeps in memory and saves whole, again and again (the app's workspace).
#[derive(Debug, Default)]
pub struct Held {
    /// The document as this writer last loaded or saved it: what its next save changed is measured against this.
    base: Option<Value>,
    /// The bytes this writer last put in the file, when they are exactly `base`.
    synced: Option<Vec<u8>>,
    /// Repairs already logged and copied: what keeps coming back (an older Atlas beside this one, a page bug) is
    /// recorded once, not at every save.
    reported: HashSet<String>,
}

impl Held {
    /// [`load`], remembering what the caller now holds.
    pub fn load(&mut self, path: &Path, spec: &Spec) -> Result<Loaded, Error> {
        *self = Self::default();
        let loaded = load(path, spec)?;
        self.base = Some(loaded.doc.clone());
        Ok(loaded)
    }

    /// Put what this writer changed since its last load or save into the file, keeping what others changed meanwhile.
    /// `Ok` means confirmed: no later save of any writer that did not remove it loses it.
    pub fn save(&mut self, path: &Path, spec: &Spec, mut mine: Value) -> Result<(), Error> {
        let broken = |what: &str, u: Unusable| {
            // i18n-ignore: log
            Error::Unreadable(path.to_path_buf(), format!("{what} broke it: {u:?}"))
        };
        let fixes = (spec.repair)(&mut mine).map_err(|u| broken("the edit", u))?;
        if !fixes.is_empty() {
            let what = format!("repaired an edit: {}", describe(&fixes));
            if self.reported.insert(what.clone()) {
                log(path, &what);
            }
        }
        let _lock = lock(path)?;
        let disk = match crate::fs::read_replaced(path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io(path, e)),
        };
        // `Some`: the file moved on since this writer saw it, and this is both writers' work.
        let mut merged = None;
        if let Some(disk) = &disk
            && self.synced.as_ref() != Some(disk)
        {
            let (theirs, _) = read_or_set_aside(path, spec)?;
            if let Some(bytes) = theirs.bytes.as_deref() {
                if !theirs.fixes.is_empty() && self.reported.insert(describe(&theirs.fixes)) {
                    keep_copy(path, bytes, &theirs.fixes)?;
                }
                let base = self.base.as_ref().unwrap_or(&Value::Null);
                let mut doc = merge(base, &mine, &theirs.doc);
                // The merge of two sound documents can still repeat or strand something.
                (spec.repair)(&mut doc).map_err(|u| broken("the merge", u))?;
                merged = Some(doc).filter(|d| *d != mine);
            }
        }
        let bytes = encode(spec, merged.as_ref().unwrap_or(&mine));
        if disk.as_ref() != Some(&bytes) {
            write(path, &bytes)?;
        }
        self.synced = merged.is_none().then_some(bytes);
        self.base = Some(mine);
        Ok(())
    }
}

/// Three-way merge: `mine` and `theirs` both started at `base`. A change only one side made stays; objects merge key by
/// key and lists item by item (by `id`, else by value); what one side removed stays removed (a key the other changed is
/// kept, a list item is not); where both changed one value, `mine` (the later write) wins.
pub fn merge(base: &Value, mine: &Value, theirs: &Value) -> Value {
    if mine == base {
        return theirs.clone();
    }
    if theirs == base || mine == theirs {
        return mine.clone();
    }
    match (mine, theirs) {
        // A different `type` or `kind` is another thing under the same key (a layout leaf that became a split): taking
        // half of each would be neither.
        (Value::Object(m), Value::Object(t))
            if m.get("type") == t.get("type") && m.get("kind") == t.get("kind") =>
        {
            Value::Object(merge_objects(base.as_object(), m, t))
        }
        (Value::Array(m), Value::Array(t)) => Value::Array(merge_lists(
            base.as_array().map_or(&[], Vec::as_slice),
            m,
            t,
        )),
        _ => mine.clone(),
    }
}

fn merge_objects(
    base: Option<&Map<String, Value>>,
    mine: &Map<String, Value>,
    theirs: &Map<String, Value>,
) -> Map<String, Value> {
    let was = |k: &str| base.and_then(|b| b.get(k));
    let mut out = Map::new();
    for (k, m) in mine {
        match (was(k), theirs.get(k)) {
            (b, Some(t)) => out.insert(k.clone(), merge(b.unwrap_or(&Value::Null), m, t)),
            (None, None) => out.insert(k.clone(), m.clone()),
            // They removed it (or never wrote this default): gone, unless I changed it meanwhile.
            (Some(b), None) if b == m => None,
            (Some(_), None) => out.insert(k.clone(), m.clone()),
        };
    }
    for (k, t) in theirs {
        if !mine.contains_key(k) && was(k).is_none() {
            out.insert(k.clone(), t.clone());
        }
    }
    out
}

/// What makes two items of a list the same item: the `id`, else the whole value; the `n`th of equal ones is its own
/// (an argv may repeat a word).
type ItemKey = (String, usize);

fn keys(items: &[Value]) -> Vec<ItemKey> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    items
        .iter()
        .map(|v| {
            let k = match v.get("id").and_then(Value::as_str) {
                Some(id) => id.to_string(),
                None => v.to_string(),
            };
            let n = seen.entry(k.clone()).or_default();
            *n += 1;
            (k, *n)
        })
        .collect()
}

fn merge_lists(base: &[Value], mine: &[Value], theirs: &[Value]) -> Vec<Value> {
    let (bk, mk, tk) = (keys(base), keys(mine), keys(theirs));
    let index = |k: &[ItemKey]| -> HashMap<ItemKey, usize> { k.iter().cloned().zip(0..).collect() };
    let (bi, mi, ti) = (index(&bk), index(&mk), index(&tk));
    let mut kept: HashMap<&ItemKey, Value> = HashMap::new();
    for (k, m) in mk.iter().zip(mine) {
        match (bi.get(k), ti.get(k)) {
            (b, Some(&t)) => {
                let b = b.map_or(&Value::Null, |&b| &base[b]);
                kept.insert(k, merge(b, m, &theirs[t]));
            }
            (None, None) => {
                kept.insert(k, m.clone());
            }
            (Some(_), None) => {}
        }
    }
    for (k, t) in tk.iter().zip(theirs) {
        if !mi.contains_key(k) && !bi.contains_key(k) {
            kept.insert(k, t.clone());
        }
    }
    // The order is mine when I reordered what all three have, else theirs; the other side's new items go after their
    // neighbour.
    let shared = |order: &[ItemKey]| -> Vec<ItemKey> {
        order
            .iter()
            .filter(|k| bi.contains_key(*k) && mi.contains_key(*k) && ti.contains_key(*k))
            .cloned()
            .collect()
    };
    let (first, second) = if shared(&mk) != shared(&bk) {
        (&mk, &tk)
    } else {
        (&tk, &mk)
    };
    let mut order: Vec<&ItemKey> = first.iter().filter(|k| kept.contains_key(k)).collect();
    let mut at = 0;
    for k in second {
        if let Some(found) = order.iter().position(|o| *o == k) {
            at = found + 1;
        } else if kept.contains_key(k) {
            order.insert(at, k);
            at += 1;
        }
    }
    order.into_iter().filter_map(|k| kept.remove(k)).collect()
}

/// `atlas doctor --data`: one file's condition, and what was done about it.
#[derive(Debug, Serialize, PartialEq)]
pub struct FileReport {
    pub file: String,
    pub path: PathBuf,
    pub status: Status,
    /// Repairs needed (or made).
    pub fixes: Vec<Fix>,
    /// Why it cannot be used.
    pub error: Option<String>,
    /// Where this run put the old bytes.
    pub copy: Option<PathBuf>,
    /// Old bytes kept by earlier repairs, this run's included.
    pub copies: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Missing,
    /// Wrong, and `--fix` would repair it.
    Repairable,
    Repaired,
    /// Cannot be read, and `--fix` would set it aside.
    Unreadable,
    SetAside,
    /// Written by a newer Atlas: left alone.
    Newer,
    /// Cannot be opened or written.
    Error,
}

impl Status {
    /// Something is still wrong with the file.
    pub fn is_problem(self) -> bool {
        matches!(
            self,
            Status::Repairable | Status::Unreadable | Status::Newer | Status::Error
        )
    }
}

/// The files `<name>.<tag>-<unix_ms>` beside `path`, oldest first within a tag.
fn copies(path: &Path, tags: &[&str]) -> Vec<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let prefixes: Vec<String> = tags.iter().map(|t| format!("{name}.{t}-")).collect();
    let mut out: Vec<PathBuf> = path
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            prefixes.iter().any(|p| n.to_string_lossy().starts_with(p))
        })
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// Look at `path` with the same rules the app uses, and with `fix` apply them.
pub fn check(path: &Path, spec: &Spec, fix: bool) -> FileReport {
    let mut report = FileReport {
        file: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path: path.to_path_buf(),
        status: Status::Ok,
        fixes: Vec::new(),
        error: None,
        copy: None,
        copies: Vec::new(),
    };
    let found = read(path, spec);
    match found {
        Ok(r) if r.bytes.is_none() => report.status = Status::Missing,
        Ok(r) if r.fixes.is_empty() => {}
        Ok(r) => {
            report.status = Status::Repairable;
            report.fixes = r.fixes;
        }
        Err(Error::Unreadable(_, why)) => {
            report.status = Status::Unreadable;
            report.error = Some(why);
        }
        Err(e) => {
            report.status = match e {
                Error::Newer(..) => Status::Newer,
                _ => Status::Error,
            };
            report.error = Some(e.to_string());
        }
    }
    if fix && matches!(report.status, Status::Repairable | Status::Unreadable) {
        let done = lock(path).and_then(|_lock| {
            let (r, aside) = read_or_set_aside(path, spec)?;
            if let Some(aside) = aside {
                return Ok(Some((Status::SetAside, aside)));
            }
            let Some(bytes) = r.bytes.as_deref().filter(|_| !r.fixes.is_empty()) else {
                return Ok(None); // another process repaired it first
            };
            let copy = keep_copy(path, bytes, &r.fixes)?;
            write(path, &encode(spec, &r.doc))?;
            Ok(Some((Status::Repaired, copy)))
        });
        match done {
            Ok(Some((status, copy))) => (report.status, report.copy) = (status, Some(copy)),
            Ok(None) => report.status = Status::Ok,
            Err(e) => (report.status, report.error) = (Status::Error, Some(e.to_string())),
        }
    }
    report.copies = copies(path, &["corrupt", "repaired"]);
    report
}

#[cfg(test)]
mod tests;
