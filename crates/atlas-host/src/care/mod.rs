//! hostd looking after itself (#1570): its log ([`log`]), its state files ([`state`]), the parts it runs ([`Part`]),
//! its health ([`health`]), the restart of a sick one (`restart`) and why it ended ([`ends`]).
//!
//! What it finds is kept in `<dir>/hostd/care.json`, so `atlas hostd --check --json` and `atlas doctor` say it also
//! when hostd is stuck or gone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
mod awake;
pub(crate) mod daemon;
pub mod ends;
pub mod health;
pub mod limits;
pub mod log;
#[cfg(unix)]
pub(crate) mod new_login;
pub(crate) mod restart;
pub mod state;

/// Unclean ends this close together are a crash loop ([`LOOP_ENDS`] of them).
const LOOP_MS: u64 = 60_000;
const LOOP_ENDS: usize = 3;
/// What the watchdog gives a lock before doing without.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// A part of hostd that can be off while terminals keep working.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Crew,
    Chat,
    Phone,
    LanguageServers,
}

impl Part {
    pub const ALL: [Part; 4] = [Part::Chat, Part::Crew, Part::Phone, Part::LanguageServers];

    /// In the order they come back after a crash loop: first what a person waits for, on a crew server its crew.
    pub fn coming_back(crew_host: bool) -> [Part; 4] {
        let mut order = Self::ALL;
        if crew_host {
            order.swap(0, 1);
        }
        order
    }

    pub fn name(self) -> &'static str {
        match self {
            Part::Crew => "crew",
            Part::Chat => "chat",
            Part::Phone => "phone",
            Part::LanguageServers => "language_servers",
        }
    }

    /// The part a command of the protocol belongs to; `None` for what a part being off must not stop.
    pub fn of_command(cmd: &str) -> Option<Part> {
        match cmd.split('_').next()? {
            "crew" | "crewmate" => Some(Part::Crew),
            "chat" => Some(Part::Chat),
            "mobile" => Some(Part::Phone),
            "lsp" => Some(Part::LanguageServers),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Off {
    pub part: Part,
    /// `panic` | `failed` | `crash_loop`
    pub code: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stuck {
    pub at_ms: u64,
    pub sample: Option<PathBuf>,
}

/// hostd cannot write its folder: a full disk, permissions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Unwritable {
    pub at_ms: u64,
    pub error: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Large {
    pub at_ms: u64,
    pub bytes: u64,
}

/// `care.json`, and what [`Care::report`] answers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub run: ends::Run,
    pub last_end: Option<ends::End>,
    /// When the recent unclean ends were seen (unix ms).
    pub ends: Vec<u64>,
    pub crash_loop: bool,
    /// When a sick hostd was ended to be restarted (unix ms), for the last hour.
    pub restarts: Vec<u64>,
    pub parts_off: Vec<Off>,
    pub damaged: Vec<state::Damaged>,
    pub stuck: Option<Stuck>,
    pub memory: Option<Large>,
    pub unwritable: Option<Unwritable>,
    /// The login this hostd started in is over (`atlas_core::sys::login_ended`): what its terminals start is cut off
    /// from the system until another hostd, started in the new login, takes its place.
    pub login_ended: bool,
}

/// A running hostd's own record.
#[derive(Default)]
pub struct Care {
    /// `None`: keeps nothing on disk (the dry run's hub, the lab).
    file: Option<PathBuf>,
    report: Mutex<Report>,
    /// Some part is off: read before every command.
    any_off: AtomicBool,
    on_change: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
}

fn file_in(dir: &Path) -> PathBuf {
    dir.join("hostd").join("care.json")
}

/// What the hostd of `dir` last recorded, running or not.
pub fn read(dir: &Path) -> Option<Report> {
    serde_json::from_slice(&std::fs::read(file_in(dir)).ok()?).ok()
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Care {
    /// The record of `dir` as the last hostd left it.
    pub fn open(dir: &Path) -> Care {
        Care {
            file: Some(file_in(dir)),
            report: Mutex::new(read(dir).unwrap_or_default()),
            any_off: AtomicBool::new(false),
            on_change: Default::default(),
        }
    }

    /// Start this run: tell why the last one ended, unless it handed over to this one (`takeover`). Returns the end
    /// to tell the person about.
    pub fn begin(
        &self,
        takeover: bool,
        crash_dir: &Path,
        memory: impl FnOnce() -> Vec<atlas_core::machine::incidents::Incident>,
    ) -> Option<ends::End> {
        let boot = atlas_core::sys::boot_id();
        let now = now_ms();
        let mut told = None;
        self.update(|r| {
            let last = std::mem::take(&mut r.run);
            r.parts_off.clear();
            r.stuck = None;
            r.memory = None;
            r.login_ended = false;
            if !takeover && last.pid != 0 {
                let crashed = ends::crash_report(crash_dir, last.pid, last.started_ms);
                let incidents = if last.clean { Vec::new() } else { memory() };
                let end = ends::classify(&last, &boot, crashed, &incidents);
                if end.unclean() {
                    r.ends.push(now);
                    told = Some(end.clone());
                }
                r.last_end = Some(end);
            }
            r.ends.retain(|at| now.saturating_sub(*at) < LOOP_MS);
            r.crash_loop = r.ends.len() >= LOOP_ENDS;
            // Kept while looping: the part hostd died turning back on stays off.
            let starting = last.starting.filter(|_| r.crash_loop);
            r.run = ends::Run {
                pid: std::process::id(),
                boot,
                version: env!("CARGO_PKG_VERSION").into(),
                started_ms: now,
                beat_ms: now,
                starting,
                ..ends::Run::default()
            };
        });
        told
    }

    pub fn report(&self) -> Report {
        self.report.lock().clone()
    }

    pub fn update(&self, f: impl FnOnce(&mut Report)) {
        let mut report = self.report.lock();
        f(&mut report);
        self.keep(&report);
    }

    /// [`update`](Self::update) for the watchdog, which must not wait on a part that is stuck with the record.
    fn try_update(&self, f: impl FnOnce(&mut Report)) {
        if let Some(mut report) = self.report.try_lock_for(LOCK_WAIT) {
            f(&mut report);
            self.keep(&report);
        }
    }

    fn keep(&self, report: &Report) {
        self.any_off
            .store(!report.parts_off.is_empty(), Ordering::Release);
        // A full disk: the terminals go on; the health watch notices, says it once and says when it is over.
        let _ = self.save(report);
    }

    fn save(&self, report: &Report) -> std::io::Result<()> {
        // A daemon whose folder was removed (it is leaving for that) must not make it again.
        let dir = self.file.as_deref().and_then(|f| f.parent()?.parent());
        let Some(file) = self.file.as_ref().filter(|_| dir.is_some_and(Path::is_dir)) else {
            return Ok(());
        };
        let bytes = serde_json::to_vec(report).map_err(std::io::Error::other)?;
        atlas_core::fs::write_atomic(file, &bytes, atlas_core::fs::Mode::OwnerOnly)
    }

    pub fn beat(&self, at_ms: u64) {
        self.try_update(|r| r.run.beat_ms = at_ms);
    }

    pub fn ending(&self, clean: bool) {
        self.update(|r| {
            r.run.clean = clean;
            r.run.panicked = !clean;
            r.run.beat_ms = now_ms();
            r.run.starting = None;
        });
    }

    pub(crate) fn stuck(&self, at_ms: u64, sample: Option<PathBuf>) {
        self.try_update(|r| r.stuck = Some(Stuck { at_ms, sample }));
    }

    pub(crate) fn grew(&self, at_ms: u64, bytes: u64) {
        self.try_update(|r| r.memory = Some(Large { at_ms, bytes }));
    }

    /// The result of the last try to write hostd's folder: said once when it starts failing, forgotten by itself
    /// when it works again.
    pub(crate) fn disk(&self, wrote: std::io::Result<()>) {
        let Some(was) = self
            .report
            .try_lock_for(LOCK_WAIT)
            .map(|r| r.unwritable.is_some())
        else {
            return;
        };
        match (wrote, was) {
            (Err(e), false) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas hostd: cannot write its folder ({e}): terminals and chats go on, unsaved"
                );
                self.try_update(|r| {
                    r.unwritable = Some(Unwritable {
                        at_ms: now_ms(),
                        error: e.to_string(),
                    });
                });
                self.changed();
            }
            (Ok(()), true) => {
                // i18n-ignore: log
                eprintln!("atlas hostd: its folder can be written again");
                self.try_update(|r| r.unwritable = None);
                self.changed();
            }
            _ => {}
        }
    }

    /// Whether the login hostd started in is over: said once, and for good.
    pub(crate) fn login(&self, ended: bool) {
        let known = self
            .report
            .try_lock_for(LOCK_WAIT)
            .is_none_or(|r| r.login_ended);
        if !ended || known {
            return;
        }
        // i18n-ignore: log
        eprintln!(
            "atlas hostd: the login it started in is over: its terminals cannot open windows, sign or use SSH until it restarts"
        );
        self.try_update(|r| r.login_ended = true);
        self.changed();
    }

    /// Call `f` whenever what the person should be told changes.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_change.set(Box::new(f));
    }

    fn changed(&self) {
        if let Some(f) = self.on_change.get() {
            f();
        }
    }

    /// Turn `part` off, and say why.
    pub fn off(&self, part: Part, code: &str, detail: &str) {
        // i18n-ignore: log
        eprintln!("atlas hostd: {} is off ({code}): {detail}", part.name());
        self.update(|r| {
            r.parts_off.retain(|o| o.part != part);
            r.parts_off.push(Off {
                part,
                code: code.into(),
                detail: detail.into(),
            });
        });
        self.changed();
    }

    pub fn on(&self, part: Part) {
        if self.is_off(part) {
            self.update(|r| r.parts_off.retain(|o| o.part != part));
            self.changed();
        }
    }

    pub fn is_off(&self, part: Part) -> bool {
        self.any_off.load(Ordering::Acquire)
            && self.report.lock().parts_off.iter().any(|o| o.part == part)
    }

    pub fn any_off(&self) -> bool {
        self.any_off.load(Ordering::Acquire)
    }

    /// A panic that was caught: it turns `part` off and is not why hostd ends.
    pub fn caught(&self, part: Part, detail: &str) {
        self.update(|r| r.run.caught_ms = now_ms());
        self.off(part, "panic", detail);
    }

    /// Debug builds only: `ATLAS_HOSTD_BREAK=<part>`, or that name in `<dir>/hostd/break`, makes that part panic when
    /// it starts, for the tests of everything that happens after.
    fn broken(&self, part: Part) {
        let asked = fault().or_else(|| {
            let file = self.file.as_ref()?.with_file_name("break");
            cfg!(debug_assertions)
                .then(|| std::fs::read_to_string(file).ok())
                .flatten()
        });
        if asked.is_some_and(|a| a.trim() == part.name()) {
            panic!("broken on purpose: {}", part.name());
        }
    }

    /// Run `start`, the start of `part`: a panic or an error turns the part off instead of ending hostd.
    pub fn start(&self, part: Part, start: impl FnOnce() -> Result<(), String>) {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.broken(part);
            start()
        })) {
            Ok(Ok(())) => self.on(part),
            Ok(Err(e)) => self.off(part, "failed", &e),
            Err(p) => self.caught(part, &panic_text(&*p)),
        }
    }
}

/// One failure of each code of hostd's own health (`protocol::REPLY_CODES`, the clients' catalog test).
#[cfg(test)]
pub(crate) fn samples() -> Vec<atlas_core::progress::Coded> {
    vec![
        atlas_core::progress::Coded::new(
            crate::protocol::PART_OFF,
            serde_json::json!({ "part": "crew" }),
            "crew is off: terminals work. See `atlas hostd --check`",
        ),
        limits::over(
            Path::new("/home/u/.atlas/crew/c1/usage-19000.jsonl.gz"),
            64 << 20,
        ),
    ]
}

/// The part whose code a source file is.
fn part_of_source(file: &str) -> Option<Part> {
    let file = file.replace('\\', "/");
    let under = |folder: &str| file.contains(folder);
    if under("atlas-host/src/crew/") {
        Some(Part::Crew)
    } else if under("atlas-host/src/chat/") {
        Some(Part::Chat)
    } else if under("atlas-host/src/mobile/") {
        Some(Part::Phone)
    } else if under("atlas-lsp/src/") || under("atlas-host/src/lsp.rs") {
        Some(Part::LanguageServers)
    } else {
        None
    }
}

/// A panic anywhere in a part, its background tasks too, turns that part off. Once per process: the daemon's own.
pub fn watch_panics(care: &std::sync::Arc<Care>) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let care = std::sync::Arc::downgrade(care);
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // The crash report first: the record below says this panic was survived.
            before(info);
            let part = info.location().and_then(|l| part_of_source(l.file()));
            if let Some((part, care)) = part.zip(care.upgrade()) {
                care.caught(part, &panic_text(info.payload()));
            }
        }));
    });
}

pub fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// The fault a test asked for (`ATLAS_HOSTD_BREAK`); never in a release build.
pub(crate) fn fault() -> Option<String> {
    #[cfg(debug_assertions)]
    return std::env::var("ATLAS_HOSTD_BREAK").ok();
    #[cfg(not(debug_assertions))]
    None
}

/// The parts a crash loop starts without, each with why: all of them, to be turned back on one at a time, except the
/// one hostd died turning on.
pub fn loop_plan(report: &Report) -> BTreeMap<Part, bool> {
    if !report.crash_loop {
        return BTreeMap::new();
    }
    Part::ALL
        .into_iter()
        .map(|p| (p, report.run.starting.as_deref() != Some(p.name())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begin(dir: &Path) -> (Care, Option<ends::End>) {
        let care = Care::open(dir);
        let end = care.begin(false, &dir.join("crashes"), Vec::new);
        (care, end)
    }

    #[test]
    fn three_unclean_ends_in_a_minute_are_a_crash_loop_and_clean_ones_are_not() {
        let d = tempfile::tempdir().unwrap();
        for _ in 0..5 {
            begin(d.path()).0.ending(true);
        }
        assert!(!read(d.path()).unwrap().crash_loop);
        let _first = begin(d.path());
        for n in 1..=3 {
            let (care, end) = begin(d.path());
            assert_eq!(end.unwrap().cause, ends::Cause::Signal);
            assert_eq!(care.report().crash_loop, n >= 3, "end {n}");
        }
    }

    #[test]
    fn the_part_hostd_died_turning_on_stays_off() {
        let d = tempfile::tempdir().unwrap();
        for _ in 0..4 {
            begin(d.path());
        }
        let (care, _) = begin(d.path());
        care.update(|r| r.run.starting = Some("phone".into()));
        let (care, _) = begin(d.path());
        let plan = loop_plan(&care.report());
        assert!(!plan[&Part::Phone]);
        assert!(plan[&Part::Crew]);
    }

    /// The path a panic names is the one the compiler was given, on either kind of separator.
    #[test]
    fn a_panic_is_charged_to_the_part_its_file_is_in() {
        assert_eq!(part_of_source(file!()), None);
        assert_eq!(
            part_of_source("crates/atlas-host/src/crew/hub.rs"),
            Some(Part::Crew)
        );
        assert_eq!(
            part_of_source("crates\\atlas-lsp\\src\\server.rs"),
            Some(Part::LanguageServers)
        );
        assert_eq!(part_of_source("crates/atlas-host/src/pty/mod.rs"), None);
    }

    #[test]
    fn a_part_that_panics_at_its_start_is_off_and_named() {
        let d = tempfile::tempdir().unwrap();
        let care = Care::open(d.path());
        care.start(Part::Crew, || panic!("bad store"));
        care.start(Part::Chat, || Ok(()));
        let off = read(d.path()).unwrap().parts_off;
        assert_eq!(off.len(), 1);
        assert_eq!(
            (off[0].part, off[0].code.as_str(), off[0].detail.as_str()),
            (Part::Crew, "panic", "bad store")
        );
        assert!(care.is_off(Part::Crew) && !care.is_off(Part::Chat));
        assert_eq!(Part::of_command("crewmate_list"), Some(Part::Crew));
        assert_eq!(Part::of_command("pty_open"), None);
    }
}
