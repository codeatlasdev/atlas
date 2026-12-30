//! Where a crewmate can live (`docs/crew.md`, "On your own computer"): the places a person chooses from, and what this
//! computer records once it hosts crewmates itself.
//!
//! A crew server hosts them because it was started as one. A person's own computer hosts them from the first
//! `crew_host_start` on: the record below is what says so after a restart. It is one file of the crew folder, so an
//! Atlas from before it ignores it.

use std::path::Path;
use std::sync::atomic::Ordering;

use atlas_core::fs::{Mode, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::server::Hub;

const FILE: &str = "crew/this-computer.json";
/// The clock of the trigger ticker (30 s) this late means the computer slept or was off in between.
const GAP_S: u64 = 150;

impl Hub {
    /// Whether crewmates live here: a crew server, or a computer whose owner asked for one.
    pub(crate) fn hosts_crew(&self) -> bool {
        self.crew_host || self.local_crew.load(Ordering::SeqCst)
    }

    /// A crewmate's pane on a person's own computer is the crewmate's, never one of the person's agents: it is left
    /// out of what lists and pushes their status. A crew server has no other agents to tell it from.
    pub(crate) fn hides_pane(&self, pane: &str) -> bool {
        !self.crew_host && crate::crew::pane::is_crewmate_pane(pane)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    /// The last time hostd was seen awake (unix seconds).
    beat: u64,
    /// The last time nothing could run here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    off: Option<Off>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Off {
    pub since: u64,
    pub until: u64,
}

/// Whether the hostd at `dir` hosts crewmates because its owner asked for one on this computer.
pub fn hosted(dir: &Path) -> bool {
    dir.join(FILE).is_file()
}

fn load(dir: &Path) -> Record {
    std::fs::read(dir.join(FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(dir: &Path, record: &Record) -> Result<(), String> {
    let path = dir.join(FILE);
    let parent = path.parent().unwrap_or(dir);
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    write_atomic(&path, &bytes, Mode::OwnerOnly).map_err(|e| format!("{}: {e}", path.display()))
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `crew_host_start`: this computer hosts crewmates from now on, and hostd comes back when the person logs in. Does
/// nothing on a crew server, and nothing new when asked again.
pub(crate) fn start(hub: &Hub) -> Result<Value, String> {
    if !hub.crew_host {
        if !hosted(&hub.dir) {
            save(
                &hub.dir,
                &Record {
                    beat: now_s(),
                    off: None,
                },
            )?;
        }
        hub.local_crew.store(true, Ordering::SeqCst);
        // As a crew server has it from its start: a read-only command never has to make one.
        let _ = hub.crew.audit.signer();
        if let Some(program) = hub.login_program.clone() {
            let dir = hub.dir.clone();
            tokio::task::spawn_blocking(move || start_at_login(&dir, &program));
        }
    }
    Ok(json!({"always_on": hub.crew_host}))
}

/// hostd comes back after a restart of the computer. The OS service is the one the desktop already registers, with its
/// refusals (a debug build, a dir or a HOME that is not the person's own); Windows has no such service, so it is the
/// person's `Run` key.
fn start_at_login(dir: &Path, program: &Path) {
    #[cfg(unix)]
    if let Some(svc) = crate::service::hostd::for_dir(dir, program)
        && let Err(e) = crate::service::hostd::register(&svc, dir)
    {
        // i18n-ignore: log
        eprintln!("atlas crew: hostd does not come back by itself after a restart: {e:?}");
    }
    #[cfg(windows)]
    {
        use atlas_core::sys::CommandExt as _;
        if cfg!(debug_assertions)
            || dir != atlas_core::paths::atlas_home()
            || std::env::var_os(crate::paths::DIR_ENV).is_some()
        {
            return;
        }
        // `conhost --headless`: a console program started from the Run key would open a window.
        let run = format!(
            "conhost.exe --headless \"{}\" hostd --dir \"{}\"",
            program.display(),
            dir.display()
        );
        let added = std::process::Command::new("reg")
            .no_window()
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "AtlasHostd",
                "/t",
                "REG_SZ",
                "/f",
                "/d",
            ])
            .arg(run)
            .output();
        if !added.is_ok_and(|o| o.status.success()) {
            // i18n-ignore: log
            eprintln!("atlas crew: hostd does not come back by itself after a restart: reg add");
        }
    }
}

/// Note that the computer is awake; a gap since the last note is time it was off.
pub(crate) fn beat(hub: &Hub) {
    if hub.local_crew.load(Ordering::SeqCst)
        && let Err(e) = beat_at(&hub.dir, now_s())
    {
        // i18n-ignore: log
        eprintln!("atlas crew: {e}");
    }
}

fn beat_at(dir: &Path, now: u64) -> Result<(), String> {
    let mut record = load(dir);
    if record.beat > 0 && now.saturating_sub(record.beat) > GAP_S {
        record.off = Some(Off {
            since: record.beat,
            until: now,
        });
    }
    record.beat = now;
    save(dir, &record)
}

/// What a client says about the computer a crewmate lives on, when it is not a server that is always on: it stops
/// while this computer sleeps or is off ("off since" the last answer the client had), and wakes with it.
pub(crate) fn state(dir: &Path) -> Value {
    let mut v = json!({"always_on": false});
    if let Some(off) = load(dir).off {
        v["off"] = json!(off);
    }
    v
}

/// Whether hostd has to stay up with no terminal, client or phone: a crewmate lives here that may be due to work.
pub(crate) fn on_duty(hub: &Hub) -> bool {
    hub.local_crew.load(Ordering::SeqCst)
        && hub
            .crew
            .store
            .list_crewmates()
            .iter()
            .any(|c| hub.crew.store.crewmate_status(&c.id) != crate::crew::store::Status::Archived)
}

/// One place a crewmate (and, later, an agent started by hand) can run. The fields that a computer of the person also
/// has are the ones `computer_list` gives them (`id`, `name`, `here`, `os`, `link`, `why`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Place {
    /// `""` for this computer, `ssh:<target>` or `iroh:<node>` for a server, the node key for another computer.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub here: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// `live`, `connecting`, `away` or `update_needed`; absent when nothing has asked (a server, from a terminal).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub can_host: bool,
    /// Why it cannot: `no_route` (crew commands do not travel to another computer of yours yet).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ThisComputer,
    Computer,
    Server,
}

/// Every place, this computer first, then the person's other computers, then their crew servers. `registry` is where
/// the desktop keeps the servers (`~/.atlas`); `computers` is the `computer_list` reply of the local hostd, `Null` from
/// one that has none.
pub fn places(registry: &Path, computers: &Value) -> Vec<Place> {
    let mut all = vec![Place {
        id: String::new(),
        name: crate::server::hostname(),
        kind: Kind::ThisComputer,
        here: true,
        os: Some(std::env::consts::OS.into()),
        link: Some("live".into()),
        can_host: true,
        why: None,
    }];
    let text = |v: &Value| v.as_str().map(str::to_owned);
    for c in computers["computers"].as_array().into_iter().flatten() {
        if c["here"] == true {
            continue;
        }
        let Some(id) = text(&c["id"]) else { continue };
        all.push(Place {
            name: text(&c["name"]).unwrap_or_else(|| id.clone()),
            id,
            kind: Kind::Computer,
            here: false,
            os: text(&c["os"]),
            link: text(&c["link"]),
            can_host: false,
            why: Some("no_route"),
        });
    }
    all.extend(
        crate::crew::relay::registered(registry)
            .into_iter()
            .map(|(id, name)| Place {
                id,
                name,
                kind: Kind::Server,
                here: false,
                os: None,
                link: None,
                can_host: true,
                why: None,
            }),
    );
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_in_the_beats_is_time_the_computer_was_off() {
        let d = tempfile::tempdir().unwrap();
        save(
            d.path(),
            &Record {
                beat: 1000,
                off: None,
            },
        )
        .unwrap();
        beat_at(d.path(), 1030).unwrap();
        assert_eq!(state(d.path()), json!({"always_on": false}));
        beat_at(d.path(), 9000).unwrap();
        beat_at(d.path(), 9030).unwrap();
        assert_eq!(
            state(d.path()),
            json!({"always_on": false, "off": {"since": 1030, "until": 9000}})
        );
    }

    #[test]
    fn places_are_this_computer_then_the_other_computers_then_the_servers() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("desktop")).unwrap();
        std::fs::write(
            d.path().join("desktop/crew-servers.json"),
            r#"[{"host":"atlas-crew@srv","name":"srv"},{"host":"abc","name":"Ship","transport":"iroh"}]"#,
        )
        .unwrap();
        let computers = json!({"computers": [
            {"id": "me", "name": "here", "here": true},
            {"id": "n1", "name": "studio", "here": false, "os": "linux", "link": "away"},
        ]});
        let got: Vec<_> = places(d.path(), &computers)
            .into_iter()
            .map(|p| (p.id, p.kind, p.can_host))
            .collect();
        assert_eq!(
            got,
            [
                (String::new(), Kind::ThisComputer, true),
                ("n1".into(), Kind::Computer, false),
                ("ssh:atlas-crew@srv".into(), Kind::Server, true),
                ("iroh:abc".into(), Kind::Server, true),
            ]
        );
    }
}
