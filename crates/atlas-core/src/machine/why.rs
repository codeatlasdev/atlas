//! Who is using the machine: every process under its owner. An owner is what the hygiene registry recorded (the
//! session tag, `(pid, start)` of a root or a member, a directory made for a session), found on the process or on one
//! of its parents. What has none is outside Atlas, by app. Pure: the process table is a parameter.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::Serialize;

use crate::agents;
use crate::hygiene::{Dir, Member, Root};

/// One live process.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    pub pid: u32,
    pub ppid: u32,
    /// Start as Unix seconds, 0 when unknown.
    pub start: u64,
    pub name: String,
    /// The command line; the name where the OS will not say.
    pub command: String,
    /// Percent of one core.
    pub cpu: f64,
    /// Bytes.
    pub mem: u64,
    /// The `ATLAS_SESSION` tag (Linux only).
    pub session: Option<String>,
    /// The project of its working directory, read for coding agents only.
    pub project: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Agent,
    Tests,
    Build,
    DevServer,
    Browser,
    Other,
}

/// What one owner runs, summed by kind and program.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    pub what: What,
    pub name: String,
    pub processes: usize,
    pub cpu: f64,
    pub mem: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    /// `null`: nothing Atlas recorded; outside Atlas unless `atlas`.
    pub session: Option<String>,
    /// Atlas itself: its app, its own services and the helpers they started.
    pub atlas: bool,
    /// The session's label, or the app's name.
    pub name: String,
    /// The first process of an agent tree started outside Atlas: what a person ends.
    pub pid: Option<u32>,
    pub project: Option<String>,
    /// The owner or project is a guess (read from a command line), not a record.
    pub suspected: bool,
    pub processes: usize,
    pub cpu: f64,
    pub mem: u64,
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Total {
    pub processes: usize,
    pub cpu: f64,
    pub mem: u64,
}

/// Who a process belongs to: what tells two groups apart.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Who<'a> {
    session: Option<&'a str>,
    atlas: bool,
    name: String,
    project: Option<String>,
    suspected: bool,
    pid: Option<u32>,
}

/// What names owners and projects.
struct Records<'a> {
    by_identity: HashMap<(u32, u64), &'a str>,
    roots: &'a [Root],
    dirs: &'a [Dir],
    /// Project folders a command line may mention.
    projects: Vec<&'a str>,
}

impl<'a> Records<'a> {
    fn new(roots: &'a [Root], members: &'a [Member], dirs: &'a [Dir]) -> Self {
        let home = dirs::home_dir();
        Self {
            by_identity: members
                .iter()
                .map(|m| ((m.pid, m.start), m.session.as_str()))
                .chain(roots.iter().map(|r| ((r.pid, r.start), r.session.as_str())))
                .collect(),
            roots,
            dirs,
            projects: roots
                .iter()
                .filter_map(|r| r.project.as_deref())
                // A terminal opened in the home folder is not a project: every command line would name it.
                .filter(|p| {
                    let p = Path::new(p);
                    p.parent().is_some_and(|up| up.parent().is_some())
                        && !home.as_deref().is_some_and(|h| h.starts_with(p))
                })
                .collect(),
        }
    }

    /// The owner of the process at `chain[0]`, `chain` being it and its parents.
    fn owner(&self, samples: &'a [Sample], chain: &[usize]) -> Who<'a> {
        let recorded = chain.iter().find_map(|&j| {
            let s = &samples[j];
            s.session
                .as_deref()
                .or_else(|| self.by_identity.get(&(s.pid, s.start)).copied())
        });
        // Only a command line naming a folder made for a session: a guess.
        let guessed = || {
            chain.iter().find_map(|&j| {
                self.dirs.iter().find_map(|d| {
                    let session = d.session.as_deref()?;
                    names(&samples[j].command, &d.path.to_string_lossy()).then_some(session)
                })
            })
        };
        let Some(id) = recorded.or_else(guessed) else {
            return self.outside(samples, chain);
        };
        let root = self.roots.iter().find(|r| r.session == id);
        Who {
            session: Some(id),
            atlas: false,
            name: root.map_or_else(|| id.to_string(), |r| base(&r.label).to_string()),
            project: root
                .and_then(|r| r.project.as_deref())
                .map(|p| base(p).to_string()),
            suspected: recorded.is_none(),
            pid: None,
        }
    }

    /// Nobody Atlas knows: a coding agent is its own row with all it started, the rest goes by app.
    fn outside(&self, samples: &[Sample], chain: &[usize]) -> Who<'a> {
        let agent = chain
            .iter()
            .rev()
            .copied()
            .find(|&j| agents::by_bin(&program(&samples[j])).is_some());
        if agent.is_none() && chain.iter().any(|&j| is_atlas(&samples[j])) {
            return Who {
                session: None,
                atlas: true,
                name: "Atlas".into(),
                project: None,
                suspected: false,
                pid: None,
            };
        }
        // A helper (a web view, an XPC service) counts for the app it works for.
        let app = || chain.iter().copied().find(|&j| !is_helper(&samples[j]));
        let at = &samples[agent.or_else(app).unwrap_or(chain[0])];
        let mentioned = || {
            self.projects
                .iter()
                .filter(|p| names(&at.command, p))
                .max_by_key(|p| p.len())
                .map(|p| base(p).to_string())
        };
        let project = at.project.clone().or_else(mentioned);
        Who {
            session: None,
            atlas: false,
            name: program(at),
            // Read from a working directory or a command line, never recorded.
            suspected: project.is_some(),
            project,
            pid: agent.map(|_| at.pid),
        }
    }
}

/// Every sample in exactly one group, heaviest memory first.
pub fn groups(
    samples: &[Sample],
    roots: &[Root],
    members: &[Member],
    dirs: &[Dir],
) -> (Total, Vec<Group>) {
    let at: HashMap<u32, usize> = samples
        .iter()
        .enumerate()
        .map(|(i, s)| (s.pid, i))
        .collect();
    let records = Records::new(roots, members, dirs);
    let mut owned: BTreeMap<Who, BTreeMap<(What, String), Run>> = BTreeMap::new();
    for (i, sample) in samples.iter().enumerate() {
        let who = records.owner(samples, &ancestors(samples, &at, i));
        let name = program(sample);
        let what = what(&name, &sample.command);
        let run = owned
            .entry(who)
            .or_default()
            .entry((what, name.clone()))
            .or_insert_with(|| Run {
                what,
                name,
                processes: 0,
                cpu: 0.0,
                mem: 0,
            });
        run.processes += 1;
        run.cpu += sample.cpu;
        run.mem += sample.mem;
    }
    let mut total = Total::default();
    let mut out: Vec<Group> = owned
        .into_iter()
        .map(|(who, runs)| {
            let mut runs: Vec<Run> = runs.into_values().collect();
            runs.sort_by_key(|r| std::cmp::Reverse(r.mem));
            let g = Group {
                session: who.session.map(str::to_string),
                atlas: who.atlas,
                name: who.name,
                pid: who.pid,
                project: who.project,
                suspected: who.suspected,
                processes: runs.iter().map(|r| r.processes).sum(),
                cpu: runs.iter().map(|r| r.cpu).sum(),
                mem: runs.iter().map(|r| r.mem).sum(),
                runs,
            };
            total.processes += g.processes;
            total.cpu += g.cpu;
            total.mem += g.mem;
            g
        })
        .collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.mem));
    (total, out)
}

/// Sum the outside-Atlas groups after the `keep` heaviest into one, named `other`.
pub fn fold(groups: Vec<Group>, keep: usize) -> Vec<Group> {
    let mut outside = 0;
    let mut rest: Option<Group> = None;
    let mut out = Vec::new();
    for g in groups {
        let other = g.session.is_none() && !g.atlas;
        outside += usize::from(other);
        if !other || outside <= keep {
            out.push(g);
            continue;
        }
        let r = rest.get_or_insert_with(|| Group {
            session: None,
            atlas: false,
            name: "other".into(),
            pid: None,
            project: None,
            suspected: false,
            processes: 0,
            cpu: 0.0,
            mem: 0,
            runs: Vec::new(),
        });
        r.processes += g.processes;
        r.cpu += g.cpu;
        r.mem += g.mem;
    }
    out.extend(rest);
    out
}

/// `i` and its parents, nearest first. A parent counts only when it started no later than its child (pids are reused).
pub(super) fn ancestors(samples: &[Sample], at: &HashMap<u32, usize>, i: usize) -> Vec<usize> {
    let mut chain = vec![i];
    let mut child = &samples[i];
    while child.ppid > 1 {
        let Some(&j) = at.get(&child.ppid) else { break };
        if chain.contains(&j) || samples[j].start > child.start {
            break;
        }
        chain.push(j);
        child = &samples[j];
    }
    chain
}

/// Whether `command` mentions `path` itself or something inside it.
fn names(command: &str, path: &str) -> bool {
    !path.is_empty()
        && command.match_indices(path).any(|(i, _)| {
            matches!(
                command[i + path.len()..].chars().next(),
                None | Some('/' | ' ' | '"' | '\'')
            )
        })
}

fn base(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

/// Atlas's own programs: the desktop app, `atlas hostd`, runners. Another tool may be called `atlas` too.
fn is_atlas(s: &Sample) -> bool {
    let name = program(s);
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "Atlas" | "Atlas Dev" | "atlas-desktop" => true,
        "atlas" => {
            let mut args = s.command.split_whitespace();
            args.next().is_some_and(|a| a.contains(".atlas"))
                || matches!(args.next(), Some("hostd" | "dev" | "mcp" | "run" | "hook"))
        }
        _ => false,
    }
}

/// A macOS XPC service: a web view's process, say. Its parent in the table is launchd.
pub(super) fn is_helper(s: &Sample) -> bool {
    s.command.contains(".xpc/Contents/MacOS/")
}

/// The macOS app a command runs from (`/Applications/Safari.app/…`), the outermost one. Xcode's bundled tools
/// (`git`, `clang`) are programs of their own.
fn bundle(command: &str) -> Option<&str> {
    let end = command.find(".app/")?;
    (command.starts_with('/') && !command.contains(".app/Contents/Developer/"))
        .then(|| base(&command[..end]))
}

/// The program's file name; inside an app bundle, the app's.
pub(super) fn program(s: &Sample) -> String {
    if let Some(app) = bundle(&s.command) {
        return app.to_string();
    }
    let first = s.command.split_whitespace().next().unwrap_or(&s.name);
    base(first).to_string()
}

fn what(program: &str, command: &str) -> What {
    let lower = program.to_ascii_lowercase();
    if [
        "chrome", "chromium", "firefox", "safari", "webkit", "headless",
    ]
    .iter()
    .any(|b| lower.contains(b))
    {
        return What::Browser;
    }
    if agents::by_bin(program).is_some() {
        return What::Agent;
    }
    let has = |w: &str| command.split_whitespace().any(|a| base(a) == w);
    if [
        "test",
        "nextest",
        "cargo-nextest",
        "vitest",
        "pytest",
        "playwright",
    ]
    .iter()
    .any(|w| has(w))
    {
        What::Tests
    } else if ["build", "rustc", "clippy", "clippy-driver", "tsc"]
        .iter()
        .any(|w| has(w))
    {
        What::Build
    } else if has("dev") || has("vite") {
        What::DevServer
    } else {
        What::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hygiene::{DirKind, Kind, Owner};

    fn p(pid: u32, ppid: u32, command: &str) -> Sample {
        let name = command.split_whitespace().next().unwrap_or_default();
        Sample {
            pid,
            ppid,
            start: 1000 + u64::from(pid),
            name: name.rsplit('/').next().unwrap_or_default().into(),
            command: command.into(),
            cpu: 10.0,
            mem: 100,
            session: None,
            project: None,
        }
    }

    fn root(session: &str, pid: u32, label: &str, project: &str) -> Root {
        Root {
            session: session.into(),
            owner: Owner { pid: 1, start: 1 },
            pid,
            start: 1000 + u64::from(pid),
            kind: Kind::Terminal,
            label: label.into(),
            project: Some(project.into()),
            started_at: 0,
        }
    }

    fn of<'a>(groups: &'a [Group], session: &str) -> &'a Group {
        groups
            .iter()
            .find(|g| g.session.as_deref() == Some(session))
            .unwrap_or_else(|| panic!("no group of {session}: {groups:#?}"))
    }

    fn pids_in(g: &Group) -> usize {
        g.runs.iter().map(|r| r.processes).sum()
    }

    #[test]
    fn a_session_keeps_what_it_started_in_a_temp_folder_and_the_browser_it_opened() {
        let roots = [root("s1", 100, "/usr/local/bin/omp", "/work/atlas")];
        let dirs = [Dir {
            path: "/tmp/atlas-s1".into(),
            cap_bytes: 1,
            kind: DirKind::BrowserProfile,
            session: Some("s1".into()),
            owner: None,
            project: None,
            created_at: 0,
        }];
        let members = [Member {
            session: "s1".into(),
            pid: 300,
            start: 1300,
            name: "bun".into(),
        }];
        let samples = [
            p(100, 1, "omp"),
            p(200, 100, "bun test"),
            // Daemonized: only the record names its owner, and its child follows it.
            p(300, 1, "bun /tmp/x/vite dev"),
            p(301, 300, "esbuild --service"),
            // Opened through the OS: no record, its profile is the session's folder.
            p(
                400,
                1,
                "chrome-headless-shell --user-data-dir=/tmp/atlas-s1/profile",
            ),
            p(401, 400, "chrome-headless-shell --type=renderer"),
        ];
        let (total, groups) = groups(&samples, &roots, &members, &dirs);
        assert_eq!(total.processes, 6);
        let owned: Vec<&Group> = groups.iter().filter(|g| g.session.is_some()).collect();
        assert_eq!(
            owned.iter().map(|g| pids_in(g)).sum::<usize>(),
            6,
            "{groups:#?}"
        );
        // What is recorded is a fact; what a command line says is marked.
        let sure = owned
            .iter()
            .find(|g| !g.suspected)
            .expect("a recorded group");
        assert_eq!((sure.name.as_str(), sure.processes), ("omp", 4));
        assert_eq!(sure.project.as_deref(), Some("atlas"));
        let guessed = owned.iter().find(|g| g.suspected).expect("a guessed group");
        assert_eq!(guessed.processes, 2);
        let whats: Vec<What> = sure.runs.iter().map(|r| r.what).collect();
        for w in [What::Agent, What::Tests, What::DevServer] {
            assert!(whats.contains(&w), "{w:?} missing in {whats:?}");
        }
        assert_eq!(guessed.runs[0].what, What::Browser);
    }

    #[test]
    fn a_reused_pid_is_not_owned() {
        let roots = [root("s1", 100, "omp", "/work/atlas")];
        let mut stranger = p(100, 1, "Safari");
        stranger.start = 5000;
        let (_, groups) = groups(&[stranger], &roots, &[], &[]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].session, None);
    }

    #[test]
    fn a_tag_names_the_session_even_without_a_record() {
        let mut orphan = p(500, 1, "cargo build");
        orphan.session = Some("s9".into());
        let (_, groups) = groups(&[orphan], &[], &[], &[]);
        assert_eq!(of(&groups, "s9").runs[0].what, What::Build);
    }

    #[test]
    fn what_has_no_owner_is_outside_atlas_by_app_and_the_project_it_names_is_a_guess() {
        let roots = [root("s1", 9999, "omp", "/work/atlas")];
        let samples = [
            p(10, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty"),
            p(20, 10, "claude --resume"),
            p(21, 20, "node /work/elsewhere/x"),
            p(25, 10, "node /work/atlas/node_modules/.bin/tsc"),
            p(30, 1, "/Applications/Safari.app/Contents/MacOS/Safari"),
            p(
                31,
                1,
                "/Applications/Safari.app/Contents/XPCServices/web --x",
            ),
            p(
                40,
                1,
                "/Applications/Xcode.app/Contents/Developer/usr/bin/git status",
            ),
        ];
        let (_, groups) = groups(&samples, &roots, &[], &[]);
        assert!(groups.iter().all(|g| g.session.is_none()), "{groups:#?}");
        let by = |name: &str, project: Option<&str>| {
            groups
                .iter()
                .find(|g| g.name == name && g.project.as_deref() == project)
                .unwrap_or_else(|| panic!("no {name} {project:?}: {groups:#?}"))
        };
        assert_eq!(by("Safari", None).processes, 2);
        assert_eq!(by("git", None).processes, 1);
        assert_eq!(by("Ghostty", None).processes, 1);
        assert_eq!(by("claude", None).processes, 2);
        assert!(by("node", Some("atlas")).suspected);
        assert!(!by("Safari", None).suspected);
    }

    // Regression: alpha.32 listed "Atlas" and its web views ("com.apple.WebKit.WebContent") as outside Atlas.
    #[test]
    fn atlas_itself_and_what_it_runs_is_never_outside_atlas() {
        let web = "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent";
        let samples = [
            p(
                10,
                1,
                "/Applications/Atlas.app/Contents/MacOS/atlas-desktop",
            ),
            // The sampler hands a web view to the app responsible for it.
            p(11, 10, web),
            p(20, 1, "/Users/x/.atlas/bin/atlas hostd"),
            p(21, 20, "git status"),
            p(30, 1, "/Applications/WhatsApp.app/Contents/MacOS/WhatsApp"),
            p(31, 30, web),
            // Another tool of the same name is not ours.
            p(40, 1, "atlas migrate apply"),
        ];
        let (_, groups) = groups(&samples, &[], &[], &[]);
        let ours: Vec<&Group> = groups.iter().filter(|g| g.atlas).collect();
        assert_eq!(ours.len(), 1, "{groups:#?}");
        assert_eq!((ours[0].name.as_str(), ours[0].processes), ("Atlas", 4));
        let mut outside: Vec<(&str, usize)> = groups
            .iter()
            .filter(|g| !g.atlas)
            .map(|g| (g.name.as_str(), g.processes))
            .collect();
        outside.sort_unstable();
        assert_eq!(outside, [("WhatsApp", 2), ("atlas", 1)]);
        // Folding the small apps never swallows Atlas.
        assert!(fold(groups, 0).iter().any(|g| g.atlas));
    }

    // Twelve sessions of several projects read as one `omp` row answered nothing (#1459).
    #[test]
    fn each_agent_started_outside_atlas_is_a_row_of_its_project_with_what_it_opened() {
        let agent = |pid: u32, ppid: u32, project: Option<&str>| Sample {
            project: project.map(Into::into),
            ..p(pid, ppid, "omp")
        };
        let samples = [
            p(10, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty"),
            agent(20, 10, Some("atlas")),
            p(
                21,
                20,
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            ),
            // A subagent is part of the tree that started it, wherever it works.
            agent(22, 20, Some("scratch")),
            agent(30, 10, Some("atlas")),
            agent(40, 10, Some("r2k")),
            agent(50, 10, None),
        ];
        let (_, groups) = groups(&samples, &[], &[], &[]);
        let rows: Vec<(Option<u32>, Option<&str>, usize, bool)> = groups
            .iter()
            .filter(|g| g.name == "omp")
            .map(|g| (g.pid, g.project.as_deref(), g.processes, g.suspected))
            .collect();
        for want in [
            (Some(20), Some("atlas"), 3, true),
            (Some(30), Some("atlas"), 1, true),
            (Some(40), Some("r2k"), 1, true),
            (Some(50), None, 1, false),
        ] {
            assert!(rows.contains(&want), "{want:?} missing in {rows:?}");
        }
        assert_eq!(rows.len(), 4, "{rows:?}");
    }

    #[test]
    fn the_groups_add_up_to_the_total_whatever_the_table_holds() {
        // A small generator: parents before and after their children, cycles, reused starts.
        let mut seed = 7u64;
        let mut next = move |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..200 {
            let n = 1 + next(40) as u32;
            let mut samples = Vec::new();
            for pid in 1..=n {
                let cmd =
                    ["omp", "bun test", "Safari", "cargo build", "vite dev"][next(5) as usize];
                let mut s = p(pid, next(u64::from(n) + 3) as u32, cmd);
                s.start = next(5);
                s.cpu = next(400) as f64 / 4.0;
                s.mem = next(1 << 30);
                if next(9) == 0 {
                    s.session = Some("tag".into());
                }
                samples.push(s);
            }
            let roots = [
                root("s1", 2, "omp", "/work/a"),
                root("s2", 5, "zsh", "/work/b"),
            ];
            let (total, groups) = groups(&samples, &roots, &[], &[]);
            assert_eq!(total.processes, samples.len());
            assert_eq!(total.mem, samples.iter().map(|s| s.mem).sum::<u64>());
            assert_eq!(groups.iter().map(|g| g.mem).sum::<u64>(), total.mem);
            assert_eq!(
                groups.iter().map(|g| g.processes).sum::<usize>(),
                total.processes
            );
            assert!((groups.iter().map(|g| g.cpu).sum::<f64>() - total.cpu).abs() < 1e-6);
            let folded = fold(groups.clone(), 1);
            assert_eq!(folded.iter().map(|g| g.mem).sum::<u64>(), total.mem);
            assert_eq!(
                folded.iter().map(|g| g.processes).sum::<usize>(),
                total.processes
            );
            assert!(folded.iter().filter(|g| g.session.is_none()).count() <= 2);
            for g in &groups {
                assert_eq!(g.runs.iter().map(|r| r.mem).sum::<u64>(), g.mem);
                assert_eq!(pids_in(g), g.processes);
            }
        }
    }
}
