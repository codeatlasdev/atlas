//! Toolchain caches of the machine (#1461): what each one is, what in it was not used for a while, who is using it now,
//! and which other scheduled cleaner deletes it too. Read-only: nothing here removes a file (apply is #1349's).
//!
//! Rules: what was used in the last 24 hours always stays; a running tool protects its own cache and no other; bun's
//! install cache is never a candidate (every worktree's `node_modules` links into it); a last use that cannot be read
//! keeps the entry.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::sys::dirsize;

const DAY: u64 = 24 * 3600;
/// An entry unused for this long is a candidate.
const KEEP_DAYS: u64 = 14;
/// The same while the disk is nearly full.
const KEEP_DAYS_PRESSURE: u64 = 2;
/// The disk counts as nearly full under this percent free.
const PRESSURE_FREE_PCT: u8 = 10;

/// The system whose cache paths are meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Linux,
    Windows,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Linux
        }
    }
}

/// What counts as one entry of a cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Every file.
    File,
    /// Every item this many levels below a root (1: its children); a folder is as recent as its newest file.
    Child(usize),
}

/// One known cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cache {
    pub id: &'static str,
    /// The folders whose content the cache is.
    pub roots: Vec<PathBuf>,
    pub unit: Unit,
    /// Whether the tool moves the modification time on use (Go does); otherwise the access time counts too.
    pub mtime_is_use: bool,
    /// Programs that use it.
    pub tools: &'static [&'static str],
    /// How the content comes back: `download` or `rebuild`.
    pub comes_back: &'static str,
    /// What the age of an entry counts: `use`, or `write` where reads leave no trace.
    pub age_by: &'static str,
}

/// Every cache of this system that has a folder, wherever the environment puts it.
pub fn table(env: &dyn Fn(&str) -> Option<String>, home: &Path, os: Os) -> Vec<Cache> {
    let set = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let local = || set("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"));
    let xdg = || set("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let per_os = |mac: &str, linux: &str, windows: &str| match os {
        Os::Mac => home.join("Library").join("Caches").join(mac),
        Os::Linux => xdg().join(linux),
        Os::Windows => local().join(windows),
    };
    let cargo = set("CARGO_HOME")
        .unwrap_or_else(|| home.join(".cargo"))
        .join("registry");
    let npm = set("npm_config_cache")
        .unwrap_or_else(|| match os {
            Os::Windows => local().join("npm-cache"),
            _ => home.join(".npm"),
        })
        .join("_cacache");
    let uv = set("UV_CACHE_DIR").unwrap_or_else(|| match os {
        Os::Windows => local().join("uv").join("cache"),
        _ => xdg().join("uv"),
    });
    let pip = set("PIP_CACHE_DIR").unwrap_or_else(|| per_os("pip", "pip", "pip\\Cache"));
    let gradle = set("GRADLE_USER_HOME")
        .unwrap_or_else(|| home.join(".gradle"))
        .join("caches");
    let cache = |id, roots, unit, mtime_is_use, tools, comes_back| {
        cache(os, id, roots, unit, mtime_is_use, tools, comes_back)
    };
    let mut all = vec![
        cache(
            "go-build",
            vec![set("GOCACHE").unwrap_or_else(|| per_os("go-build", "go-build", "go-build"))],
            Unit::Child(2),
            true,
            &["go", "compile", "link", "asm", "gopls"],
            "rebuild",
        ),
        cache(
            "cargo-registry",
            vec![cargo.join("cache"), cargo.join("src")],
            Unit::Child(2),
            false,
            &["cargo", "rustc", "rust-analyzer"],
            "download",
        ),
        cache(
            "npm",
            vec![npm],
            Unit::File,
            false,
            &["npm", "npx", "npm-cli.js"],
            "download",
        ),
        cache(
            "uv",
            vec![uv],
            Unit::Child(2),
            false,
            &["uv", "uvx"],
            "download",
        ),
        cache(
            "pip",
            vec![pip],
            Unit::File,
            false,
            &["pip", "pip3"],
            "download",
        ),
        cache(
            "gradle",
            vec![gradle],
            Unit::Child(3),
            false,
            &[
                "gradle",
                "gradlew",
                "GradleDaemon",
                "org.gradle.launcher.daemon.bootstrap.GradleDaemon",
            ],
            "download",
        ),
    ];
    if os == Os::Mac {
        all.push(xcode(home));
    }
    outside_bun(&mut all, &set, home);
    all
}

fn cache(
    os: Os,
    id: &'static str,
    roots: Vec<PathBuf>,
    unit: Unit,
    mtime_is_use: bool,
    tools: &'static [&'static str],
    comes_back: &'static str,
) -> Cache {
    Cache {
        id,
        roots,
        unit,
        mtime_is_use,
        tools,
        comes_back,
        // Go moves the modification time itself; Linux moves the access time (relatime); macOS and Windows do not.
        age_by: if mtime_is_use || os == Os::Linux {
            "use"
        } else {
            "write"
        },
    }
}

fn xcode(home: &Path) -> Cache {
    cache(
        Os::Mac,
        "xcode-derived-data",
        vec![home.join("Library/Developer/Xcode/DerivedData")],
        Unit::Child(1),
        false,
        &[
            "xcodebuild",
            "Xcode",
            "swift-build",
            "XCBBuildService",
            "SWBBuildService",
        ],
        "rebuild",
    )
}

/// bun's install cache is a live store: nothing inside it is ever offered, wherever a variable points.
fn outside_bun(all: &mut Vec<Cache>, set: &dyn Fn(&str) -> Option<PathBuf>, home: &Path) {
    let bun = [
        set("BUN_INSTALL_CACHE_DIR"),
        Some(home.join(".bun").join("install").join("cache")),
    ];
    all.retain_mut(|c| {
        c.roots.retain(|r| {
            !bun.iter()
                .flatten()
                .any(|b| r.starts_with(b) || b.starts_with(r))
        });
        !c.roots.is_empty()
    });
}

/// One thing a trim could remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub bytes: u64,
    /// Unix seconds of its last use, `None` when it cannot be read.
    pub used: Option<u64>,
}

/// Bytes and last use of the file or folder `found` at `path`. Links are neither followed nor counted.
fn measure(path: &Path, found: &dirsize::Entry, mtime_is_use: bool) -> (u64, Option<u64>) {
    if !found.dir {
        let used = if found.link || mtime_is_use {
            found.modified
        } else {
            found.modified.max(found.accessed)
        };
        return (if found.link { 0 } else { found.len }, used);
    }
    // A folder that cannot be listed has an unknown age.
    let Ok(inside) = dirsize::list(path) else {
        return (0, None);
    };
    let mut total = 0;
    let mut newest = None;
    let mut unread = false;
    for child in inside {
        let (bytes, used) = measure(&path.join(&child.name), &child, mtime_is_use);
        total += bytes;
        unread |= used.is_none();
        newest = newest.max(used);
    }
    // One part of unknown age makes the whole unknown; an empty folder is as old as itself.
    let used = match newest {
        _ if unread => None,
        None => found.modified,
        some => some,
    };
    (total, used)
}

fn collect(dir: &Path, unit: Unit, level: usize, mtime_is_use: bool, out: &mut Vec<Entry>) {
    for found in dirsize::list(dir).unwrap_or_default() {
        let path = dir.join(&found.name);
        let whole = match unit {
            Unit::File => !found.dir,
            Unit::Child(depth) => level == depth,
        };
        if whole {
            let (bytes, used) = measure(&path, &found, mtime_is_use);
            out.push(Entry { path, bytes, used });
        } else if found.dir {
            collect(&path, unit, level + 1, mtime_is_use, out);
        }
        // A file above the entry level is the tool's own bookkeeping.
    }
}

/// Every entry of `cache`.
pub fn entries(cache: &Cache) -> Vec<Entry> {
    let mut out = Vec::new();
    for root in &cache.roots {
        collect(root, cache.unit, 1, cache.mtime_is_use, &mut out);
    }
    out
}

/// How many days of no use make an entry a candidate, by the free space of its disk (`None`: unknown, not pressed).
pub fn keep_days(disk_free_pct: Option<u8>) -> u64 {
    match disk_free_pct {
        Some(free) if free < PRESSURE_FREE_PCT => KEEP_DAYS_PRESSURE,
        _ => KEEP_DAYS,
    }
}

/// Whether `entry` was unused long enough at `now`. Never within a day of its last use, whatever `days` says.
pub fn stale(entry: &Entry, now: u64, days: u64) -> bool {
    let limit = days.max(1) * DAY;
    entry
        .used
        .is_some_and(|used| now.saturating_sub(used) > limit)
}

/// One running process, as much of it as the question "who uses this cache" needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub name: String,
    pub command: String,
}

/// Programs whose arguments name what they really run.
const INTERPRETERS: [&str; 6] = ["node", "python", "Python", "java", "sh", "bash"];

fn base(word: &str) -> &str {
    word.rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .trim_end_matches(".exe")
}

/// The program that uses `cache` now, `None` when none does.
pub fn in_use(cache: &Cache, procs: &[Running]) -> Option<String> {
    let tool = |w: &str| {
        cache
            .tools
            .iter()
            .any(|t| base(w) == *t)
            .then(|| base(w).to_string())
    };
    procs.iter().find_map(|p| {
        // The program itself, or what an interpreter runs (`node npm-cli.js`, `python3 -m pip`, `java … GradleDaemon`).
        let runs_others = INTERPRETERS.iter().any(|i| base(&p.name).starts_with(i));
        tool(&p.name).or_else(|| {
            let mut words = p.command.split_whitespace().take(12);
            if runs_others {
                words.find_map(tool)
            } else {
                words.next().and_then(tool)
            }
        })
    })
}

/// What a trim of one cache would take.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Candidates {
    pub entries: u64,
    pub bytes: u64,
}

/// One cache as `atlas doctor --hygiene` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CacheReport {
    pub id: &'static str,
    /// `null` for Docker, whose cache is the engine's.
    pub paths: Vec<String>,
    pub bytes: Option<u64>,
    pub candidates: Option<Candidates>,
    /// The program using it: nothing in it is a candidate meanwhile.
    pub in_use: Option<String>,
    pub keep_days: u64,
    pub comes_back: &'static str,
    /// `use`, `write`, or `null` for Docker, which keeps its own ages.
    pub age_by: Option<&'static str>,
    /// The tool's own way to trim by age, where it has one.
    pub trim: Option<String>,
}

fn report_of(
    cache: &Cache,
    found: &[Entry],
    procs: &[Running],
    now: u64,
    days: u64,
) -> CacheReport {
    let in_use = in_use(cache, procs);
    let mut candidates = Candidates::default();
    if in_use.is_none() {
        for e in found.iter().filter(|e| stale(e, now, days)) {
            candidates.entries += 1;
            candidates.bytes += e.bytes;
        }
    }
    CacheReport {
        id: cache.id,
        paths: cache
            .roots
            .iter()
            .map(|r| r.to_string_lossy().into_owned())
            .collect(),
        bytes: Some(found.iter().map(|e| e.bytes).sum()),
        candidates: Some(candidates),
        in_use,
        keep_days: days,
        comes_back: cache.comes_back,
        age_by: Some(cache.age_by),
        trim: None,
    }
}

/// Docker's build cache: trimmed by the engine with an age filter. Volumes are no part of it.
pub fn docker(procs: &[Running], days: u64) -> CacheReport {
    let in_use = procs.iter().find_map(|p| {
        let mut words = p.command.split_whitespace().map(base);
        (words.next() == Some("docker")
            && words.any(|w| w == "build" || w == "buildx" || w == "bake"))
        .then(|| "docker build".to_string())
    });
    CacheReport {
        id: "docker-build-cache",
        paths: Vec::new(),
        bytes: None,
        candidates: None,
        in_use,
        keep_days: days,
        comes_back: "rebuild",
        age_by: None,
        trim: Some(format!(
            "docker builder prune --filter until={}h",
            days.max(1) * 24
        )),
    }
}

/// Every cache that exists, with what a trim would take. `free` reads the free percent of the disk holding a path.
pub fn survey(
    caches: &[Cache],
    procs: &[Running],
    now: u64,
    free: &dyn Fn(&Path) -> Option<u8>,
) -> Vec<CacheReport> {
    let present: Vec<(&Cache, u64)> = caches
        .iter()
        .filter_map(|c| {
            let root = c.roots.iter().find(|r| r.is_dir())?;
            Some((c, keep_days(free(root))))
        })
        .collect();
    // One thread a cache, each behind the person's own disk reads.
    std::thread::scope(|s| {
        let walks: Vec<_> = present
            .iter()
            .map(|(cache, days)| {
                s.spawn(|| {
                    crate::sys::lower_disk_priority();
                    report_of(cache, &entries(cache), procs, now, *days)
                })
            })
            .collect();
        walks.into_iter().filter_map(|w| w.join().ok()).collect()
    })
}

/// Every process this user can see, with its command line where the OS tells it.
pub fn running() -> Vec<Running> {
    crate::procs::table()
        .into_iter()
        .map(|p| Running {
            command: crate::sys::command_line(p.pid).unwrap_or_default(),
            name: p.name,
        })
        .collect()
}

/// Something a trim removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trimmed {
    pub path: PathBuf,
    pub bytes: u64,
    /// Unix seconds.
    pub at: u64,
}

/// Bytes trimmed that were downloaded or built again within a day; `written` reads when a path was last written.
pub fn regret(trimmed: &[Trimmed], written: &dyn Fn(&Path) -> Option<u64>) -> u64 {
    trimmed
        .iter()
        .filter(|t| written(&t.path).is_some_and(|w| w > t.at && w - t.at <= DAY))
        .map(|t| t.bytes)
        .sum()
}

/// A job the system runs on a schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The file or table that declares it.
    pub source: String,
    pub name: String,
    /// What it runs, with the content of the scripts it names.
    pub text: String,
}

/// A scheduled job that deletes files and names a cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cleaner {
    pub source: String,
    pub name: String,
    pub caches: Vec<&'static str>,
}

/// Commands that delete, in a shell or PowerShell line.
const DELETES: [&str; 10] = [
    "rm -rf",
    "rm -fr",
    "rm -r ",
    "-delete",
    "clean -cache",
    "cache clean",
    "cache purge",
    "system prune",
    "builder prune",
    "remove-item",
];

/// How a job names each cache: a piece of its path, or the tool's own wipe.
const NAMES: [(&str, &[&str]); 8] = [
    ("go-build", &["go-build", "go clean -cache", "$gocache"]),
    ("cargo-registry", &[".cargo/registry", "cargo-cache"]),
    ("npm", &[".npm/_cacache", "npm cache clean", "/.npm"]),
    ("uv", &[".cache/uv", "uv cache clean"]),
    ("pip", &["caches/pip", ".cache/pip", "pip cache purge"]),
    ("gradle", &[".gradle/caches"]),
    ("xcode-derived-data", &["deriveddata"]),
    (
        "docker-build-cache",
        &[
            "docker system prune",
            "docker builder prune",
            "docker buildx prune",
        ],
    ),
];

/// The jobs among `jobs` that delete files and name a cache, comments aside.
pub fn cleaners(jobs: &[Job]) -> Vec<Cleaner> {
    jobs.iter()
        .filter_map(|job| {
            let text: String = job
                .text
                .lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .map(|l| l.to_lowercase() + "\n")
                .collect();
            if !DELETES.iter().any(|d| text.contains(d)) {
                return None;
            }
            let caches: Vec<&'static str> = NAMES
                .iter()
                .filter(|(_, names)| names.iter().any(|n| text.contains(n)))
                .map(|(id, _)| *id)
                .collect();
            (!caches.is_empty()).then(|| Cleaner {
                source: job.source.clone(),
                name: job.name.clone(),
                caches,
            })
        })
        .collect()
}

/// `text` followed by the content of every script a word of it names (`read` answers for a file worth reading).
fn with_scripts(text: &str, read: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = text.to_string();
    for word in text.split_whitespace() {
        let word = word.trim_matches(['"', '\'']);
        if (word.starts_with('/') || word.starts_with('~') || word.starts_with('$'))
            && let Some(script) = read(word)
        {
            out.push('\n');
            out.push_str(&script);
        }
    }
    out
}

/// A LaunchAgent's property list (XML): a job when it has a schedule.
pub fn launch_agent(
    source: &str,
    plist: &str,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<Job> {
    if !["StartInterval", "StartCalendarInterval"]
        .iter()
        .any(|k| plist.contains(&format!("<key>{k}</key>")))
    {
        return None;
    }
    let after = |key: &str| plist.split(&format!("<key>{key}</key>")).nth(1);
    let string = |s: &str| {
        let s = s.split("<string>").nth(1)?;
        Some(unescape(s.split("</string>").next()?))
    };
    let arguments: Vec<String> = match after("ProgramArguments") {
        Some(rest) => rest
            .split("</array>")
            .next()
            .unwrap_or_default()
            .split("<string>")
            .skip(1)
            .filter_map(|s| s.split("</string>").next().map(unescape))
            .collect(),
        None => after("Program").and_then(string).into_iter().collect(),
    };
    Some(Job {
        source: source.to_string(),
        name: after("Label")
            .and_then(string)
            .unwrap_or_else(|| source.to_string()),
        text: with_scripts(&arguments.join(" "), read),
    })
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// A systemd timer and the service it starts: what the service's `Exec*=` lines run.
pub fn systemd_timer(source: &str, service: &str, read: &dyn Fn(&str) -> Option<String>) -> Job {
    let run: Vec<&str> = service
        .lines()
        .filter_map(|l| {
            let (key, value) = l.trim().split_once('=')?;
            key.starts_with("Exec")
                .then(|| value.trim_start_matches(['-', '@', '+', '!', ':']))
        })
        .collect();
    Job {
        source: source.to_string(),
        name: base(source).trim_end_matches(".timer").to_string(),
        text: with_scripts(&run.join("\n"), read),
    }
}

/// The scheduled lines of a crontab.
pub fn crontab(text: &str, read: &dyn Fn(&str) -> Option<String>) -> Vec<Job> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let first = words.next()?;
            // `@daily cmd`, else five time fields; `NAME=value` lines set the environment.
            let skip = if first.starts_with('@') {
                0
            } else if first.contains('=') {
                return None;
            } else {
                4
            };
            let command = words.skip(skip).collect::<Vec<_>>().join(" ");
            (!command.is_empty()).then(|| Job {
                source: "crontab".to_string(),
                name: command.clone(),
                text: with_scripts(&command, read),
            })
        })
        .collect()
}

/// A script worth reading for what it deletes: a small text file.
fn read_script(home: &Path, word: &str) -> Option<String> {
    let path = word
        .strip_prefix("~/")
        .or_else(|| word.strip_prefix("$HOME/"))
        .map_or_else(|| PathBuf::from(word), |rest| home.join(rest));
    let meta = std::fs::metadata(&path).ok()?;
    (meta.is_file() && meta.len() <= 256 * 1024).then_some(())?;
    std::fs::read_to_string(path).ok()
}

/// The user's scheduled jobs; `None` where they are not read (Windows).
pub fn scheduled_jobs(home: &Path, os: Os) -> Option<Vec<Job>> {
    let read = |word: &str| read_script(home, word);
    let files = |dir: PathBuf, ext: &str| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == ext))
            .collect::<Vec<_>>()
    };
    let mut jobs = Vec::new();
    match os {
        Os::Windows => return None,
        Os::Mac => {
            for path in files(home.join("Library/LaunchAgents"), "plist") {
                // A binary property list is not text: it is left unread.
                let Ok(plist) = std::fs::read_to_string(&path) else {
                    continue;
                };
                jobs.extend(launch_agent(&path.to_string_lossy(), &plist, &read));
            }
        }
        Os::Linux => {
            for timer in files(home.join(".config/systemd/user"), "timer") {
                if let Ok(service) = std::fs::read_to_string(timer.with_extension("service")) {
                    jobs.push(systemd_timer(&timer.to_string_lossy(), &service, &read));
                }
            }
        }
    }
    let cron = std::process::Command::new("crontab")
        .arg("-l")
        .stdin(std::process::Stdio::null())
        .output();
    if let Ok(out) = cron
        && out.status.success()
    {
        jobs.extend(crontab(&String::from_utf8_lossy(&out.stdout), &read));
    }
    Some(jobs)
}

#[cfg(test)]
#[path = "caches_tests.rs"]
mod tests;
