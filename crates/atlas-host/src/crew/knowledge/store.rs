//! The files of organization memory: `<hostd dir>/knowledge/<scope>.jsonl`, one line per version of a record, the last
//! line of an id is the record. The folder is 0700 and its files 0600: it belongs to the crew user, which no crewmate's
//! agent is, so the only way in is a hook route that names its caller by token.
//!
//! Lines are read and appended the way every crew log is (`store::jsonl`: a torn last line costs that one record). A
//! file is compacted when it passes [`MAX_FILE_BYTES`] or holds twice its live records: superseded versions go, and so
//! do expired and retracted records [`KEEP_RETRACTED_DAYS`] after they were. A line this version cannot read (a newer
//! format) is kept as it is.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};

use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};

use super::policy::{self, Policy};
use super::record::{Record, Status, VERSION};
use super::scope::Scope;
use crate::crew::store::{Taint, jsonl};
use crate::paths;

/// A file this long is looked at for compaction after an append.
pub(crate) const MAX_FILE_BYTES: u64 = 256 * 1024;
/// How long an expired or retracted record is kept before compaction drops it, in days.
pub(crate) const KEEP_RETRACTED_DAYS: u64 = 30;
const POLICY: &str = "policy.json";
/// Which crewmates ran a task a stranger's text started, and are not yet known to be free of it (`taint`).
const MARKS: &str = "tainted-since.json";
/// Files shorter than this are never compacted: nothing to gain.
const COMPACT_FROM_BYTES: u64 = 32 * 1024;

/// A crewmate that ran a task a stranger's text started.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Mark {
    pub taint: Taint,
    pub since: u64,
    /// Bumped by every tainted task that starts: a clearing that read an older number does not clear (`unmark_if`).
    #[serde(default)]
    pub generation: u64,
}

/// The store. Every change goes through [`Knowledge::write`], which holds the one lock.
pub(crate) struct Knowledge {
    dir: PathBuf,
    lock: Mutex<()>,
}

/// What a change may do while it holds the lock.
pub(crate) struct Tx<'a> {
    k: &'a Knowledge,
    _held: MutexGuard<'a, ()>,
}

impl Knowledge {
    pub(crate) fn new(hostd_dir: &Path) -> Self {
        Self {
            dir: hostd_dir.join("knowledge"),
            lock: Mutex::new(()),
        }
    }

    /// Hold the lock for a read-modify-write.
    pub(crate) fn write<R>(&self, f: impl FnOnce(&Tx) -> R) -> R {
        let tx = Tx {
            k: self,
            _held: self.lock.lock(),
        };
        f(&tx)
    }

    fn path(&self, scope: &Scope) -> PathBuf {
        self.dir.join(scope.file())
    }

    /// The files that hold records of `scope`: its own, and for a repository those written when its scope was spelled
    /// as the URL was typed (`project:https://github.com/Acme/API`). A record stays in the file it was born in, so an
    /// older hostd still reads what changed.
    fn files(&self, scope: &Scope) -> Vec<PathBuf> {
        let own = self.path(scope);
        if !matches!(scope, Scope::Project(_)) {
            return vec![own];
        }
        // tree-access: hostd's own knowledge folder under the hostd dir; names are hashes
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return vec![own];
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p != &own
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("project-") && n.ends_with(".jsonl"))
                    && read_file(p)
                        .records
                        .first()
                        .is_some_and(|r| Scope::parse(&r.scope).is_ok_and(|s| &s == scope))
            })
            .collect();
        // The older files first: their records are the older ones.
        files.sort();
        files.push(own);
        files
    }

    /// The records of one scope: the last version of each id, oldest first.
    pub(crate) fn read(&self, scope: &Scope) -> Vec<Record> {
        let mut records: Vec<Record> = self
            .files(scope)
            .iter()
            .flat_map(|p| read_file(p).records)
            .collect();
        records.iter_mut().for_each(spell);
        records.sort_by_key(|r| r.ts);
        records
    }

    /// Every record of every scope.
    pub(crate) fn all(&self) -> Vec<Record> {
        // tree-access: hostd's own knowledge folder under the hostd dir; names are ids or hashes
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return vec![];
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .collect();
        files.sort();
        let mut records: Vec<Record> = files.iter().flat_map(|p| read_file(p).records).collect();
        records.iter_mut().for_each(spell);
        records
    }

    pub(crate) fn find(&self, id: &str) -> Option<Record> {
        self.all().into_iter().find(|r| r.id == id)
    }

    /// The write policy, and why it could not be read when it could not (then it is [`Policy::fail_closed`]).
    pub(crate) fn policy(&self) -> (Policy, Option<String>) {
        let path = self.dir.join(POLICY);
        // tree-access: hostd's own policy file under the hostd dir
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Policy::default(), None),
            Err(e) => {
                return (
                    Policy::fail_closed(),
                    Some(format!("{}: {e}", path.display())),
                );
            }
        };
        match serde_json::from_slice::<Policy>(&data) {
            Ok(p) if p.version == policy::VERSION => (p, None),
            Ok(p) => (
                Policy::fail_closed(),
                Some(format!(
                    "{}: version {} is not {}",
                    path.display(),
                    p.version,
                    policy::VERSION
                )),
            ),
            Err(e) => (
                Policy::fail_closed(),
                Some(format!("{}: {e}", path.display())),
            ),
        }
    }

    pub(crate) fn save_policy(&self, p: &Policy) -> io::Result<()> {
        let tx = self.lock.lock();
        self.ensure_dir()?;
        let data = serde_json::to_vec_pretty(p).map_err(io::Error::other)?;
        let r = paths::write_private(&self.dir.join(POLICY), &data);
        drop(tx);
        r
    }

    fn read_marks(&self) -> Result<BTreeMap<String, Mark>, String> {
        let path = self.dir.join(MARKS);
        // tree-access: hostd's own marks file under the hostd dir
        match std::fs::read(&path) {
            Ok(d) => serde_json::from_slice(&d).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// The taint `crewmate` is marked with and the generation of the mark. A marks file that cannot be read marks
    /// everyone: it fails closed.
    pub(crate) fn mark_state(&self, crewmate: &str) -> Option<(Taint, u64)> {
        let _held = self.lock.lock();
        match self.read_marks() {
            Ok(m) => m.get(crewmate).map(|m| (m.taint.clone(), m.generation)),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: knowledge: {e}: every crewmate is read as marked");
                Some((
                    Taint {
                        source: "unknown".into(),
                        reason: "marks_unreadable".into(),
                    },
                    0,
                ))
            }
        }
    }

    pub(crate) fn mark_of(&self, crewmate: &str) -> Option<Taint> {
        self.mark_state(crewmate).map(|(t, _)| t)
    }

    /// Mark `crewmate`: a mark already there keeps its first taint and time, and its generation goes up. A marks file that
    /// cannot be read is left as it is (rewriting it would drop every other crewmate's mark): everyone already reads as
    /// marked.
    pub(crate) fn mark(&self, crewmate: &str, taint: &Taint, now: u64) {
        let _held = self.lock.lock();
        let Ok(mut marks) = self.read_marks() else {
            return;
        };
        let m = marks.entry(crewmate.to_string()).or_insert(Mark {
            taint: taint.clone(),
            since: now,
            generation: 0,
        });
        m.generation += 1;
        self.save_marks(&marks);
    }

    /// Take the mark of `crewmate` off, unless a tainted task started since `generation` was read (the clearing began
    /// before it: it knew nothing of its processes).
    pub(crate) fn unmark_if(&self, crewmate: &str, generation: u64) {
        let _held = self.lock.lock();
        let Ok(mut marks) = self.read_marks() else {
            return;
        };
        if marks
            .get(crewmate)
            .is_some_and(|m| m.generation == generation)
        {
            marks.remove(crewmate);
            self.save_marks(&marks);
        }
    }

    /// The crewmate is gone: its mark goes whatever its generation.
    pub(crate) fn unmark(&self, crewmate: &str) {
        let _held = self.lock.lock();
        let Ok(mut marks) = self.read_marks() else {
            return;
        };
        if marks.remove(crewmate).is_some() {
            self.save_marks(&marks);
        }
    }

    fn save_marks(&self, marks: &BTreeMap<String, Mark>) {
        let saved = self.ensure_dir().and_then(|()| {
            let data = serde_json::to_vec_pretty(marks).map_err(io::Error::other)?;
            paths::write_private(&self.dir.join(MARKS), &data)
        });
        if let Err(e) = saved {
            // i18n-ignore: log
            eprintln!("atlas crew: knowledge: cannot keep the marks: {e}");
        }
    }

    /// The scope's file goes: its crewmate or its team is gone.
    pub(crate) fn drop_scope(&self, scope: &Scope) {
        let _held = self.lock.lock();
        // tree-access: hostd's own knowledge folder under the hostd dir; a name made of an id
        if let Err(e) = std::fs::remove_file(self.path(scope))
            && e.kind() != io::ErrorKind::NotFound
        {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: knowledge: cannot remove {}: {e}",
                scope.name_key()
            );
        }
    }

    fn ensure_dir(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            // tree-access: hostd's own knowledge folder under the hostd dir
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)
        }
        #[cfg(not(unix))]
        {
            // tree-access: hostd's own knowledge folder under the hostd dir
            std::fs::create_dir_all(&self.dir)
        }
    }
}

impl Tx<'_> {
    pub(crate) fn read(&self, scope: &Scope) -> Vec<Record> {
        self.k.read(scope)
    }

    /// Add a version of a record, durably. `now` decides what a compaction drops.
    pub(crate) fn append(&self, rec: &Record, now: u64) -> io::Result<()> {
        self.k.ensure_dir()?;
        let scope = Scope::parse(&rec.scope).map_err(io::Error::other)?;
        let held = self.k.files(&scope).into_iter().find_map(|p| {
            let found = read_file(&p).records.into_iter().find(|r| r.id == rec.id)?;
            Some((p, found.scope))
        });
        let (path, line) = match held {
            // Kept as its file spells the scope.
            Some((path, scope)) => (
                path,
                serde_json::to_string(&Record {
                    scope,
                    ..rec.clone()
                }),
            ),
            None => (self.k.path(&scope), serde_json::to_string(rec)),
        };
        let line = line.map_err(io::Error::other)?;
        let len = jsonl::append_line(&path, &line, true)?;
        if len > COMPACT_FROM_BYTES {
            // A compaction that fails costs only space: the lines are all still there.
            if let Err(e) = compact(&path, now) {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: knowledge: cannot compact {}: {e}",
                    path.display()
                );
            }
        }
        Ok(())
    }

    /// Every version of `id` gone from its file.
    pub(crate) fn remove(&self, scope: &Scope, id: &str) -> io::Result<()> {
        let path = self
            .k
            .files(scope)
            .into_iter()
            .find(|p| jsonl::read_lines(p).iter().any(|l| is_line_of(l, id)))
            .unwrap_or_else(|| self.k.path(scope));
        let kept: Vec<String> = jsonl::read_lines(&path)
            .into_iter()
            .filter(|l| !is_line_of(l, id))
            .collect();
        if kept.is_empty() {
            // tree-access: hostd's own knowledge folder under the hostd dir; a name made of an id or a hash
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        paths::write_private(&path, (kept.join("\n") + "\n").as_bytes())
    }
}

/// The record's scope in today's spelling.
fn spell(r: &mut Record) {
    if r.scope.starts_with("project:")
        && let Ok(s) = Scope::parse(&r.scope)
    {
        r.scope = s.name_key();
    }
}

fn is_line_of(line: &str, id: &str) -> bool {
    serde_json::from_str::<Record>(line).is_ok_and(|r| r.id == id)
}

struct Folded {
    /// The last version of each id, in the order the ids first appeared.
    records: Vec<Record>,
    /// Lines this version cannot read: kept, never interpreted.
    unread: Vec<String>,
    lines: usize,
}

fn read_file(path: &Path) -> Folded {
    fold(jsonl::read_lines(path))
}

fn fold(lines: Vec<String>) -> Folded {
    let mut records: Vec<Record> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut unread = vec![];
    let n = lines.len();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Record>(&line) {
            Ok(r) if r.v <= VERSION => match at.get(&r.id) {
                Some(&i) => records[i] = r,
                None => {
                    at.insert(r.id.clone(), records.len());
                    records.push(r);
                }
            },
            // A torn line, or a newer format.
            _ => unread.push(line),
        }
    }
    Folded {
        records,
        unread,
        lines: n,
    }
}

/// Rewrite `path` when it has grown past its worth. Atomic: a reader sees the old file or the new one.
fn compact(path: &Path, now: u64) -> io::Result<()> {
    let len = std::fs::metadata(path)?.len();
    let f = read_file(path);
    if len <= MAX_FILE_BYTES && f.lines <= 2 * f.records.len() + 16 {
        return Ok(());
    }
    let grace = KEEP_RETRACTED_DAYS * 86_400;
    let mut out: Vec<String> = f.unread;
    for r in f.records {
        // A pending record nobody approved is not kept past its date: nobody reads it, and it only takes the writer's room.
        if r.status == Status::Pending && r.expired(now) {
            continue;
        }
        let gone_since = match r.status {
            Status::Retracted => r.decided.as_ref().map_or(r.updated, |d| d.ts),
            _ => r.expires.filter(|e| *e <= now).unwrap_or(u64::MAX),
        };
        if gone_since != u64::MAX && now.saturating_sub(gone_since) >= grace {
            continue;
        }
        out.push(serde_json::to_string(&r).map_err(io::Error::other)?);
    }
    if out.is_empty() {
        // tree-access: hostd's own knowledge folder under the hostd dir
        return std::fs::remove_file(path);
    }
    paths::write_private(path, (out.join("\n") + "\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::actor::Actor;
    use crate::crew::knowledge::record::{Confidence, Source, digest};

    fn rec(id: &str, scope: &Scope, text: &str, rev: u32) -> Record {
        Record {
            v: VERSION,
            id: id.into(),
            rev,
            scope: scope.name_key(),
            text: text.into(),
            source: Source::owner(Actor::person("desktop")),
            taint: None,
            confidence: Confidence::Medium,
            ts: 100,
            updated: 100 + u64::from(rev),
            expires: None,
            status: Status::Active,
            decided: None,
            sha: digest(text),
            extra: Default::default(),
        }
    }

    #[test]
    fn the_last_line_of_an_id_is_the_record_and_it_survives_a_reopen() {
        let t = tempfile::tempdir().unwrap();
        let k = Knowledge::new(t.path());
        let s = Scope::Crew;
        k.write(|tx| {
            tx.append(&rec("a", &s, "one", 1), 1000).unwrap();
            tx.append(&rec("b", &s, "two", 1), 1000).unwrap();
            tx.append(&rec("a", &s, "one, better", 2), 1000).unwrap();
        });
        let got = Knowledge::new(t.path()).read(&s);
        let texts: Vec<&str> = got.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            texts,
            ["one, better", "two"],
            "first-seen order, last version"
        );
    }

    // A crash mid-append leaves a torn last line: it costs that one record, and the next append is not glued onto it.
    #[test]
    fn a_torn_last_line_costs_one_record() {
        let t = tempfile::tempdir().unwrap();
        let k = Knowledge::new(t.path());
        let s = Scope::Crew;
        k.write(|tx| tx.append(&rec("a", &s, "kept", 1), 1000).unwrap());
        let path = t.path().join("knowledge").join(s.file());
        let mut data = std::fs::read(&path).unwrap();
        data.extend_from_slice(br#"{"v":1,"id":"b","rev":1,"scope":"cr"#);
        std::fs::write(&path, data).unwrap();
        k.write(|tx| {
            tx.append(&rec("c", &s, "after the crash", 1), 1000)
                .unwrap()
        });
        let texts: Vec<String> = k.read(&s).into_iter().map(|r| r.text).collect();
        assert_eq!(texts, ["kept", "after the crash"]);
    }

    #[test]
    fn removing_an_id_removes_every_version_and_an_empty_file() {
        let t = tempfile::tempdir().unwrap();
        let k = Knowledge::new(t.path());
        let s = Scope::Crew;
        k.write(|tx| {
            tx.append(&rec("a", &s, "secret text", 1), 1000).unwrap();
            tx.append(&rec("a", &s, "secret text v2", 2), 1000).unwrap();
            tx.append(&rec("b", &s, "stays", 1), 1000).unwrap();
            tx.remove(&s, "a").unwrap();
        });
        let on_disk = std::fs::read_to_string(t.path().join("knowledge").join(s.file())).unwrap();
        assert!(!on_disk.contains("secret text") && on_disk.contains("stays"));
        k.write(|tx| tx.remove(&s, "b").unwrap());
        assert!(!t.path().join("knowledge").join(s.file()).exists());
    }

    // Compaction: superseded versions go, an expired or retracted record goes after its grace, a line this version
    // cannot read stays, everything else stays. The clock is the caller's.
    #[test]
    fn compaction_drops_what_it_says_and_keeps_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let k = Knowledge::new(t.path());
        let s = Scope::Crew;
        let day = 86_400;
        let now = 1_000 * day;
        let mut expired = rec("expired", &s, "old", 1);
        expired.expires = Some(now - 31 * day);
        let mut fresh_expired = rec("fresh-expired", &s, "recently expired", 1);
        fresh_expired.expires = Some(now - 2 * day);
        // Expired a day ago and never approved: gone at once, where an approved one waits out the grace.
        let mut stale_pending = rec("stale-pending", &s, "never approved", 1);
        stale_pending.status = Status::Pending;
        stale_pending.expires = Some(now - day);
        let mut retracted = rec("retracted", &s, "long retracted", 1);
        retracted.status = Status::Retracted;
        retracted.decided = Some(crate::crew::knowledge::record::Decided {
            by: Actor::person("desktop"),
            ts: now - 40 * day,
            reason: None,
            from: Some(Status::Active),
        });
        let path = t.path().join("knowledge").join(s.file());
        k.write(|tx| {
            tx.append(&expired, now).unwrap();
            tx.append(&fresh_expired, now).unwrap();
            tx.append(&stale_pending, now).unwrap();
            tx.append(&retracted, now).unwrap();
            for rev in 1..=40 {
                tx.append(&rec("busy", &s, &format!("version {rev}"), rev), now)
                    .unwrap();
            }
            tx.append(&rec("live", &s, &"x".repeat(1400), 1), now)
                .unwrap();
        });
        let newer = r#"{"v":99,"id":"future","something":"a later hostd wrote"}"#;
        let mut data = std::fs::read_to_string(&path).unwrap();
        data.push_str(newer);
        data.push('\n');
        // Grow past the size that makes a compaction worth looking at, with versions of one record.
        std::fs::write(&path, data).unwrap();
        k.write(|tx| {
            for rev in 41..=400 {
                tx.append(
                    &rec(
                        "busy",
                        &s,
                        &format!("version {rev} {}", "y".repeat(100)),
                        rev,
                    ),
                    now,
                )
                .unwrap();
            }
        });
        compact(&path, now).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(
            after.lines().count() < 20,
            "versions were dropped: {}",
            after.lines().count()
        );
        let ids: Vec<String> = k.read(&s).into_iter().map(|r| r.id).collect();
        assert_eq!(
            ids,
            ["fresh-expired", "busy", "live"].map(String::from),
            "{ids:?}"
        );
        assert!(
            after.contains(newer),
            "a line of a newer format is kept as it is"
        );
        assert!(
            k.read(&s)
                .iter()
                .find(|r| r.id == "busy")
                .unwrap()
                .text
                .starts_with("version 400")
        );
    }

    #[test]
    fn the_policy_is_read_from_its_own_file_and_an_unreadable_one_fails_closed() {
        let t = tempfile::tempdir().unwrap();
        let k = Knowledge::new(t.path());
        assert_eq!(k.policy(), (Policy::default(), None));
        let p = Policy::default()
            .changed(&serde_json::json!({"write": {"crew": "allow"}}))
            .unwrap();
        k.save_policy(&p).unwrap();
        assert_eq!(k.policy(), (p, None));
        let file = t.path().join("knowledge").join(POLICY);
        for bad in ["{nope", r#"{"version": 2}"#] {
            std::fs::write(&file, bad).unwrap();
            let (got, why) = k.policy();
            assert_eq!(got, Policy::fail_closed(), "{bad}");
            assert!(why.is_some(), "{bad}");
        }
    }

    #[test]
    fn a_mark_is_kept_on_disk_and_an_unreadable_file_marks_everyone() {
        let t = tempfile::tempdir().unwrap();
        let k = Knowledge::new(t.path());
        let taint = Taint::no_auto("github");
        assert_eq!(k.mark_of("a"), None);
        k.mark("a", &taint, 100);
        k.mark("a", &Taint::no_auto("webhook"), 200);
        assert_eq!(
            Knowledge::new(t.path()).mark_of("a"),
            Some(taint),
            "kept across a restart, first taint"
        );
        assert_eq!(k.mark_of("b"), None);
        k.unmark("a");
        assert_eq!(k.mark_of("a"), None);
        std::fs::write(t.path().join("knowledge").join(MARKS), "{nope").unwrap();
        assert_eq!(k.mark_of("anyone").unwrap().reason, "marks_unreadable");
    }

    /// Knowledge written when a repository's scope was spelled as its URL was typed is still this repository's.
    #[test]
    fn records_under_an_older_spelling_of_the_repository_are_read_changed_and_removed_in_place() {
        let t = tempfile::tempdir().unwrap();
        let k = Knowledge::new(t.path());
        let old = Scope::Project("https://github.com/Acme/API".into());
        std::fs::create_dir_all(t.path().join("knowledge")).unwrap();
        let old_file = t.path().join("knowledge").join(old.file());
        let line = serde_json::to_string(&rec("a", &old, "one", 1)).unwrap();
        std::fs::write(&old_file, line + "\n").unwrap();

        let now = Scope::parse("project:https://github.com/acme/api").unwrap();
        assert_eq!(Scope::parse(&old.name_key()).unwrap(), now);
        let read = k.read(&now);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].scope, now.name_key());
        assert_eq!(k.all()[0].scope, now.name_key());

        k.write(|tx| {
            tx.append(&rec("a", &now, "one, better", 2), 1000).unwrap();
            tx.append(&rec("b", &now, "two", 1), 1000).unwrap();
        });
        let texts: Vec<String> = k.read(&now).into_iter().map(|r| r.text).collect();
        assert_eq!(texts, ["one, better", "two"]);
        // The older hostd reads its own file and sees the change under its own spelling.
        let kept = read_file(&old_file).records;
        assert_eq!(
            (kept[0].text.as_str(), kept[0].scope.clone()),
            ("one, better", old.name_key())
        );

        k.write(|tx| tx.remove(&now, "a").unwrap());
        let ids: Vec<String> = k.read(&now).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["b"]);
    }
}
