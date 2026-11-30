//! A crewmate's status (#685): `active`, `paused` or `archived`, in `crew/<id>/status.json`.
//!
//! A file of its own, never a field of `crewmate.json`: a rolled-back hostd rewrites that file and drops
//! what it does not know, and a crewmate paused at night would be running again in the morning. No file
//! is `active` (every crewmate before this existed). A file that cannot be read or holds a status this
//! hostd does not know is NOT `active`: it holds the crewmate as `paused`, like an unreadable `crew.json`
//! holds the crew, until the owner resumes it (`set_status` keeps the old bytes aside).

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::CrewStore;
use crate::paths;

const FILE: &str = "status.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    /// Takes tasks and runs them, its automations fire.
    Active,
    /// Its running task is cancelled (`paused`), its queue is held and no automation fires; it still takes
    /// tasks, which wait.
    Paused,
    /// Paused, and it refuses tasks (`crew.crewmate.archived`). Every file stays.
    Archived,
}

impl Status {
    /// The wire word (`crewmate_list`'s `status`, the reply of the three commands).
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Archived => "archived",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    status: Status,
    /// Unix seconds when it took this status.
    #[serde(default)]
    since: u64,
}

impl CrewStore {
    /// `<crewmate_dir>/status.json`
    pub(crate) fn status_path(&self, id: &str) -> PathBuf {
        self.crewmate_dir(id).join(FILE)
    }

    fn read_status(&self, id: &str) -> io::Result<Status> {
        // tree-access: status.json in the crew store's own crewmate dir (hostd's, never the crewmate's work tree)
        match std::fs::read(self.status_path(id)) {
            Ok(data) => serde_json::from_slice::<File>(&data)
                .map(|f| f.status)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Status::Active),
            Err(e) => Err(e),
        }
    }

    /// The crewmate's status. Unreadable counts as `paused`, and is said in the log.
    pub(crate) fn crewmate_status(&self, id: &str) -> Status {
        self.read_status(id).unwrap_or_else(|e| {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: {} is unreadable ({e}); crewmate {id} stays paused until it is resumed",
                self.status_path(id).display()
            );
            Status::Paused
        })
    }

    /// Store `status`. An unreadable file is first kept as `status.json.corrupt-<unix_ms>`: this is the
    /// owner's explicit decision, the one way out of the fail-closed state. `active` removes the file,
    /// so a crewmate that was never touched and one that was restored look the same on disk.
    pub(crate) fn set_crewmate_status(&self, id: &str, status: Status) -> io::Result<()> {
        let dir = self.writable_dir(id)?;
        let path = dir.join(FILE);
        if self
            .read_status(id)
            .is_err_and(|e| e.kind() == io::ErrorKind::InvalidData)
        {
            let aside = paths::set_aside_corrupt(&path)?;
            // i18n-ignore: log
            eprintln!(
                "atlas crew: unreadable status.json kept as {}",
                aside.display()
            );
        }
        let data = serde_json::to_vec_pretty(&File {
            status,
            since: super::now_s(),
        })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&path, &data)
    }
}
