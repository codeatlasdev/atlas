//! The flight recorder: who held the memory in the minutes before it ran out. `atlas hostd` ticks it; it keeps the
//! last [`WINDOW_MS`] of top owners in one file, and when the pressure turns critical or the OS writes down that it ran
//! out, copies the window before that moment into an incident. Owner, project, program, CPU and memory: never a
//! command line or an environment.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::episode::{Cause, Change, Current, Episode, Event};
use super::incidents::Watch;
use super::sample::Quiet;
use super::why::{self, Group};
use crate::fs::{Mode, write_atomic};
use crate::heavy;
use crate::hygiene::{Registry, Root};
use crate::sys::{self, PressureLevel};

pub const WINDOW_MS: u64 = 30 * 60 * 1000;
/// Between samples while nothing presses, and while something does.
const CALM_MS: u64 = 30_000;
const PRESSED_MS: u64 = 10_000;
/// Owners per sample, and programs per owner.
const TOP_OWNERS: usize = 8;
const TOP_PROGRAMS: usize = 3;
const NAME_CHARS: usize = 64;
/// The rolling file never passes this.
const ROLLING_BYTES: usize = 512 * 1024;
/// Incidents kept.
const KEPT: usize = 5;
/// Two signals this close are one incident.
pub const SAME_MS: u64 = 5 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    pub cpu: f64,
    pub mem: u64,
}

/// One owner at one moment (a [`Group`] without its counts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Consumer {
    /// `null`: nothing Atlas recorded; outside Atlas unless `atlas`.
    pub session: Option<String>,
    /// Atlas itself. Absent in what an older Atlas saved.
    #[serde(default)]
    pub atlas: bool,
    pub name: String,
    pub pid: Option<u32>,
    pub project: Option<String>,
    pub suspected: bool,
    pub cpu: f64,
    pub mem: u64,
    pub programs: Vec<Program>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    /// Unix milliseconds.
    pub at: u64,
    /// Heaviest memory first.
    pub consumers: Vec<Consumer>,
}

/// An incident the recorder saw.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub at: u64,
    pub before: Vec<Frame>,
}

/// What the OS last wrote down: `marker` changes with each new report (macOS: the newest report's time; Linux: the
/// kernel's `oom_kill` count).
#[derive(Debug, Clone, Copy)]
pub struct Report {
    pub marker: u64,
    pub at: u64,
}

/// What one tick is told.
#[derive(Debug, Clone, Copy)]
pub struct Now {
    pub at: u64,
    pub level: Option<PressureLevel>,
    /// An Atlas session is alive: without one there is nothing to attribute.
    pub busy: bool,
    pub report: Option<Report>,
}

/// The owners of a `why` report, the heaviest only.
pub fn consumers(groups: Vec<Group>) -> Vec<Consumer> {
    let short = |s: String| s.chars().take(NAME_CHARS).collect::<String>();
    groups
        .into_iter()
        .take(TOP_OWNERS)
        .map(|g| Consumer {
            session: g.session,
            atlas: g.atlas,
            name: short(g.name),
            pid: g.pid,
            project: g.project.map(short),
            suspected: g.suspected,
            cpu: g.cpu,
            mem: g.mem,
            programs: g
                .runs
                .into_iter()
                .take(TOP_PROGRAMS)
                .map(|r| Program {
                    name: short(r.name),
                    cpu: r.cpu,
                    mem: r.mem,
                })
                .collect(),
        })
        .collect()
}

pub struct Recorder {
    dir: PathBuf,
    /// Held while this process is the one that writes; a second daemon waits its turn.
    lock: Option<File>,
    last: u64,
    critical: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Rolling {
    /// The last report's marker seen, to know a new one after a restart.
    marker: Option<u64>,
    frames: Vec<Frame>,
}

impl Recorder {
    /// Keeps its files in `dir`.
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            lock: None,
            last: 0,
            critical: false,
        }
    }

    /// Record, if a sample is due. `sample` reads the processes and is called only then.
    pub fn tick(&mut self, now: Now, sample: impl FnOnce() -> Vec<Consumer>) -> io::Result<()> {
        if !now.busy {
            return Ok(());
        }
        let critical = now.level == Some(PressureLevel::Critical);
        let became = critical && !self.critical;
        let every = if matches!(
            now.level,
            Some(PressureLevel::Warn | PressureLevel::Critical)
        ) {
            PRESSED_MS
        } else {
            CALM_MS
        };
        if (!became && now.at.saturating_sub(self.last) < every) || !self.own()? {
            return Ok(());
        }
        self.critical = critical;
        self.last = now.at;
        let path = self.dir.join("rolling.json");
        let mut rolling: Rolling = read(&path).unwrap_or_default();
        if let Some(r) = now.report {
            // A count that went back is a new boot, not a new report.
            if rolling.marker.is_some_and(|seen| r.marker > seen) {
                self.keep(&rolling.frames, r.at)?;
            }
            rolling.marker = Some(r.marker);
        }
        if became {
            self.keep(&rolling.frames, now.at)?;
        }
        rolling
            .frames
            .retain(|f| now.at.saturating_sub(f.at) <= WINDOW_MS);
        rolling.frames.push(Frame {
            at: now.at,
            consumers: sample(),
        });
        let mut data = serde_json::to_vec(&rolling)?;
        while data.len() > ROLLING_BYTES && rolling.frames.len() > 1 {
            rolling.frames.remove(0);
            data = serde_json::to_vec(&rolling)?;
        }
        write_atomic(&path, &data, Mode::OwnerOnly)
    }

    fn holds(&self) -> bool {
        self.lock.is_some()
    }

    fn own(&mut self) -> io::Result<bool> {
        if self.lock.is_none() {
            std::fs::create_dir_all(&self.dir)?;
            let file = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(self.dir.join("lock"))?;
            if crate::sys::try_lock(&file)? {
                self.lock = Some(file);
            }
        }
        Ok(self.lock.is_some())
    }

    /// Write the incident of the moment `at`: the frames of the window before it.
    fn keep(&self, frames: &[Frame], at: u64) -> io::Result<()> {
        let mut saved = saved(&self.dir);
        if saved.iter().any(|s| s.at.abs_diff(at) < SAME_MS) {
            return Ok(());
        }
        let before: Vec<Frame> = frames
            .iter()
            .filter(|f| f.at <= at && at - f.at <= WINDOW_MS)
            .cloned()
            .collect();
        if before.is_empty() {
            return Ok(());
        }
        saved.push(Saved { at, before });
        saved.sort_by_key(|s| s.at);
        saved.drain(..saved.len().saturating_sub(KEPT));
        write_atomic(
            &self.dir.join("incidents.json"),
            &serde_json::to_vec(&saved)?,
            Mode::OwnerOnly,
        )
    }
}

/// Where a user's recorder keeps its files, under `~/.atlas`.
pub fn dir(atlas_home: &Path) -> PathBuf {
    atlas_home.join("machine")
}

/// How often a beat comes and what it reads of time and pressure. `atlas hostd` uses [`Flight::new`]'s; a test hands
/// in its own, to see an episode without waiting minutes or running the computer out of memory.
#[derive(Clone)]
pub struct Probe {
    pub every: Duration,
    pub read: Arc<dyn Fn() -> (u64, Option<PressureLevel>) + Send + Sync>,
}

impl std::fmt::Debug for Probe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Probe").field("every", &self.every).finish()
    }
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            every: BEAT,
            read: Arc::new(|| (heavy::now_ms(), sys::mem_level())),
        }
    }
}

/// The recorder wired to this machine: what `atlas hostd` ticks.
pub struct Flight {
    probe: Probe,
    home: PathBuf,
    recorder: Recorder,
    sampler: Quiet,
    reports: Watch,
    episode: Episode,
    /// The episode that is on, as written for other processes.
    current: Option<Current>,
    /// A write of this episode already failed and was reported: a full disk fails every beat.
    complained: bool,
}

/// How often to call [`Flight::beat`]; it samples this often only under pressure.
pub const BEAT: Duration = Duration::from_millis(PRESSED_MS);

impl Flight {
    pub fn new(atlas_home: &Path) -> Self {
        Self::probing(atlas_home, Probe::default())
    }

    pub fn probing(atlas_home: &Path, probe: Probe) -> Self {
        Self {
            probe,
            home: atlas_home.to_path_buf(),
            recorder: Recorder::new(&dir(atlas_home)),
            sampler: Quiet::default(),
            reports: Watch::default(),
            episode: Episode::default(),
            current: None,
            complained: false,
        }
    }

    /// `terminals`: this daemon has live ones. With none, no other session alive and no pressure or episode, no
    /// process is read. Returns what to tell the clients, whatever became of the files, and the first write of an
    /// episode that failed.
    pub fn beat(&mut self, terminals: bool) -> (Option<Event>, Option<io::Error>) {
        let (at, level) = (self.probe.read)();
        self.beat_at(at, level, terminals)
    }

    fn beat_at(
        &mut self,
        at: u64,
        level: Option<PressureLevel>,
        terminals: bool,
    ) -> (Option<Event>, Option<io::Error>) {
        let mut failed = None;
        let event = self.look(at, level, terminals, &mut failed);
        if self.complained {
            failed = None;
        }
        self.complained |= failed.is_some();
        (event, failed)
    }

    fn look(
        &mut self,
        at: u64,
        level: Option<PressureLevel>,
        terminals: bool,
        failed: &mut Option<io::Error>,
    ) -> Option<Event> {
        let registry = Registry::in_existing(&self.home);
        let roots = registry.roots();
        let busy = terminals || roots.iter().any(Root::alive);
        let pressed = matches!(level, Some(PressureLevel::Warn | PressureLevel::Critical));
        if !self.own(at, busy || pressed, failed) {
            return None;
        }
        let change = self.episode.observe(at, level);
        if change == Some(Change::Started) {
            self.complained = false;
        }
        if !busy && change.is_none() && !self.episode.on() {
            return None;
        }
        // The cause and the recorder's frame of this moment are one snapshot.
        let snapshot =
            (change == Some(Change::Started)).then(|| owners(&mut self.sampler, &roots, &registry));
        let event = self.tell(at, change, snapshot.as_deref(), failed);
        let now = Now {
            at,
            level,
            busy,
            report: self.reports.look(),
        };
        let sampler = &mut self.sampler;
        let ticked = self.recorder.tick(now, || {
            consumers(snapshot.unwrap_or_else(|| owners(sampler, &roots, &registry)))
        });
        *failed = failed.take().or(ticked.err());
        event
    }

    /// Whether this daemon is the one of the user that records and warns. Only that one keeps an episode, so none
    /// says "over" for a start it never told; taking the lock takes over the episode the last one left on. A folder
    /// that cannot even be locked is warned about all the same.
    fn own(&mut self, at: u64, needed: bool, failed: &mut Option<io::Error>) -> bool {
        if self.recorder.holds() {
            return true;
        }
        let left = Current::read(&dir(&self.home), at);
        if !needed && !self.episode.on() && left.is_none() {
            return false;
        }
        match self.recorder.own() {
            Ok(false) => false,
            Ok(true) => {
                if left.is_some() && !self.episode.on() {
                    self.episode = Episode::resumed();
                    self.current = left;
                }
                true
            }
            Err(e) => {
                *failed = Some(e);
                true
            }
        }
    }

    /// Keep what other processes read about the episode, and say what changed.
    fn tell(
        &mut self,
        at: u64,
        change: Option<Change>,
        groups: Option<&[Group]>,
        failed: &mut Option<io::Error>,
    ) -> Option<Event> {
        let dir = dir(&self.home);
        let (event, written) = match change {
            Some(Change::Started) => {
                let cause = groups.and_then(Cause::of);
                self.current = Some(Current {
                    since: at,
                    beat: at,
                    cause: cause.clone(),
                });
                let written = self.write_current(&dir, at);
                (Some(Event::Started { cause }), written)
            }
            Some(Change::Over) => {
                self.current = None;
                (Some(Event::Over), Current::clear(&dir))
            }
            None => (None, self.write_current(&dir, at)),
        };
        *failed = failed.take().or(written.err());
        event
    }

    fn write_current(&mut self, dir: &Path, at: u64) -> io::Result<()> {
        match &mut self.current {
            Some(current) => {
                current.beat = at;
                current.write(dir)
            }
            None => Ok(()),
        }
    }
}

/// Who is running what right now.
fn owners(sampler: &mut Quiet, roots: &[Root], registry: &Registry) -> Vec<Group> {
    let samples = sampler.samples();
    why::groups(&samples, roots, &registry.members(), &registry.dirs()).1
}

/// The incidents recorded in `dir`, oldest first.
pub fn saved(dir: &Path) -> Vec<Saved> {
    read(&dir.join("incidents.json")).unwrap_or_default()
}

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::why::Sample;

    const T: u64 = 1_800_000_000_000;

    fn owner(name: &str, mem: u64) -> Vec<Consumer> {
        vec![Consumer {
            session: Some("s1".into()),
            atlas: false,
            name: name.into(),
            pid: None,
            project: Some("atlas".into()),
            suspected: false,
            cpu: 100.0,
            mem,
            programs: vec![Program {
                name: "bun".into(),
                cpu: 100.0,
                mem,
            }],
        }]
    }

    fn at(at: u64, level: PressureLevel) -> Now {
        Now {
            at,
            level: Some(level),
            busy: true,
            report: None,
        }
    }

    #[test]
    fn a_critical_moment_keeps_who_held_the_memory_before_it_even_after_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let mut first = Recorder::new(d.path());
        first
            .tick(at(T, PressureLevel::Ok), || owner("omp", 1))
            .unwrap();
        first
            .tick(at(T + 30_000, PressureLevel::Ok), || owner("omp", 2))
            .unwrap();
        drop(first);
        let mut second = Recorder::new(d.path());
        second
            .tick(at(T + 60_000, PressureLevel::Critical), || owner("late", 9))
            .unwrap();
        // The same critical stretch is one incident.
        second
            .tick(at(T + 70_000, PressureLevel::Critical), || owner("late", 9))
            .unwrap();
        let saved = saved(d.path());
        assert_eq!(saved.len(), 1, "{saved:#?}");
        assert_eq!(saved[0].at, T + 60_000);
        let held: Vec<(u64, &str)> = saved[0]
            .before
            .iter()
            .map(|f| (f.at, f.consumers[0].name.as_str()))
            .collect();
        assert_eq!(held, [(T, "omp"), (T + 30_000, "omp")]);
    }

    // A freeze that ends in a reboot never reads "critical": the report the OS wrote is the signal.
    #[test]
    fn a_report_written_while_nothing_recorded_gets_the_window_before_its_own_time() {
        let d = tempfile::tempdir().unwrap();
        let report = |marker, when| Some(Report { marker, at: when });
        let mut first = Recorder::new(d.path());
        let calm = Now {
            report: report(1, T - 90_000_000),
            ..at(T, PressureLevel::Ok)
        };
        first.tick(calm, || owner("omp", 1)).unwrap();
        assert_eq!(saved(d.path()), [], "a report from before is not news");
        drop(first);
        let mut second = Recorder::new(d.path());
        let later = Now {
            report: report(2, T + 20_000),
            ..at(T + 3_600_000, PressureLevel::Ok)
        };
        second.tick(later, || owner("after", 1)).unwrap();
        let saved = saved(d.path());
        assert_eq!(saved.len(), 1, "{saved:#?}");
        assert_eq!(saved[0].at, T + 20_000);
        assert_eq!(saved[0].before[0].consumers[0].name, "omp");
        assert_eq!(saved[0].before.len(), 1);
    }

    #[test]
    fn the_heaviest_samples_stay_inside_the_window_and_the_disk_cap() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Recorder::new(d.path());
        let heavy = || {
            (0..40)
                .flat_map(|i| {
                    let mut c = owner(&"x".repeat(4000), i);
                    c[0].programs = vec![c[0].programs[0].clone(); 3];
                    c
                })
                .take(TOP_OWNERS)
                .collect::<Vec<_>>()
        };
        // 90 minutes, a critical moment every 10 minutes.
        for i in 0..90 {
            let level = if i % 10 == 9 {
                PressureLevel::Critical
            } else {
                PressureLevel::Warn
            };
            r.tick(at(T + i * 60_000, level), heavy).unwrap();
        }
        let size: u64 = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();
        assert!(size > 0 && size < 20 << 20, "{size} bytes");
        assert!(
            std::fs::metadata(d.path().join("rolling.json"))
                .unwrap()
                .len()
                <= ROLLING_BYTES as u64
        );
        let saved = saved(d.path());
        assert_eq!(saved.len(), KEPT);
        for s in saved {
            assert!(
                s.before
                    .iter()
                    .all(|f| f.at < s.at && s.at - f.at <= WINDOW_MS)
            );
        }
    }

    #[test]
    fn only_one_recorder_writes_and_an_idle_machine_is_not_sampled() {
        let d = tempfile::tempdir().unwrap();
        let mut a = Recorder::new(d.path());
        let mut b = Recorder::new(d.path());
        let idle = Now {
            busy: false,
            ..at(T, PressureLevel::Ok)
        };
        a.tick(idle, || panic!("no session: no sample")).unwrap();
        a.tick(at(T, PressureLevel::Ok), || owner("a", 1)).unwrap();
        b.tick(at(T + 60_000, PressureLevel::Ok), || {
            panic!("another recorder holds the files")
        })
        .unwrap();
        // Not due yet, and due sooner when something presses.
        a.tick(at(T + 10_000, PressureLevel::Ok), || panic!("too soon"))
            .unwrap();
        let mut sampled = false;
        a.tick(at(T + 10_000, PressureLevel::Warn), || {
            sampled = true;
            owner("a", 1)
        })
        .unwrap();
        assert!(sampled);
        // The holder gone, the other takes over.
        drop(a);
        let mut sampled = false;
        b.tick(at(T + 60_000, PressureLevel::Ok), || {
            sampled = true;
            owner("b", 1)
        })
        .unwrap();
        assert!(sampled);
    }

    #[test]
    fn the_wired_recorder_writes_who_is_running_and_nothing_without_a_session() {
        let home = tempfile::tempdir().unwrap();
        let file = dir(home.path()).join("rolling.json");
        let mut flight = Flight::new(home.path());
        flight.beat_at(T, Some(PressureLevel::Ok), false);
        assert!(!file.exists(), "no session: nothing read, nothing written");
        assert!(flight.beat(true).1.is_none());
        let rolling: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let owners = rolling["frames"][0]["consumers"].as_array().unwrap();
        assert!(!owners.is_empty() && owners.len() <= TOP_OWNERS);
    }

    // Pressure with no session alive is still told, and a restarted daemon does not tell it twice.
    #[test]
    fn the_wired_recorder_tells_one_start_and_one_over_across_a_restart() {
        let home = tempfile::tempdir().unwrap();
        let now = heavy::now_ms();
        let mut flight = Flight::new(home.path());
        let told = flight.beat_at(now, Some(PressureLevel::Critical), false).0;
        let Some(Event::Started { cause: Some(cause) }) = told else {
            panic!("{told:?}")
        };
        let current = Current::read(&dir(home.path()), now).unwrap();
        assert_eq!(current.cause, Some(cause));
        drop(flight);
        let mut flight = Flight::new(home.path());
        let mut told = Vec::new();
        for i in 1..=14 {
            let level = match i {
                1 => PressureLevel::Critical,
                _ => PressureLevel::Ok,
            };
            told.extend(flight.beat_at(now + i * 10_000, Some(level), false).0);
        }
        assert_eq!(told, [Event::Over]);
        assert_eq!(Current::read(&dir(home.path()), now + 140_000), None);
    }

    fn told(flight: &mut Flight, at: u64, level: PressureLevel) -> Option<Event> {
        flight.beat_at(at, Some(level), false).0
    }

    // Incident: the Mac had 0 bytes free while it swapped. The warning must not depend on a write.
    #[cfg(unix)]
    #[test]
    fn a_machine_folder_that_cannot_be_written_still_warns_and_complains_once() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = tempfile::tempdir().unwrap();
        let folder = dir(home.path());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
        let now = heavy::now_ms();
        let mut flight = Flight::new(home.path());
        let mut events = Vec::new();
        let mut errors = 0;
        for i in 0..16 {
            let level = if i < 2 {
                PressureLevel::Critical
            } else {
                PressureLevel::Ok
            };
            let (event, failed) = flight.beat_at(now + i * 10_000, Some(level), true);
            events.extend(event);
            errors += usize::from(failed.is_some());
        }
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(
                &events[..],
                [Event::Started { cause: Some(_) }, Event::Over]
            ),
            "{events:?}"
        );
        assert_eq!(errors, 1);
    }

    // A daemon that does not hold the recorder must not come to say "over" for a start it never told.
    #[test]
    fn a_second_daemon_keeps_no_episode_of_its_own() {
        let home = tempfile::tempdir().unwrap();
        let now = heavy::now_ms();
        let mut owner = Flight::new(home.path());
        assert_eq!(told(&mut owner, now, PressureLevel::Ok), None);
        owner.beat_at(now, Some(PressureLevel::Ok), true);
        let mut second = Flight::new(home.path());
        assert_eq!(told(&mut second, now, PressureLevel::Critical), None);
        drop(owner);
        for i in 1..=14 {
            assert_eq!(told(&mut second, now + i * 10_000, PressureLevel::Ok), None);
        }
    }

    #[test]
    fn nothing_from_a_command_line_reaches_the_disk() {
        let d = tempfile::tempdir().unwrap();
        let secret = Sample {
            pid: 7,
            name: "omp".into(),
            command: "/usr/bin/omp --token=hunter2 --prompt /home/me/private".into(),
            mem: 10,
            ..Sample::default()
        };
        let (_, groups) = why::groups(&[secret], &[], &[], &[]);
        Recorder::new(d.path())
            .tick(at(T, PressureLevel::Ok), || consumers(groups))
            .unwrap();
        let file = std::fs::read_to_string(d.path().join("rolling.json")).unwrap();
        assert!(file.contains("omp"), "{file}");
        for word in ["hunter2", "--token", "private"] {
            assert!(!file.contains(word), "{word} in {file}");
        }
    }
}
