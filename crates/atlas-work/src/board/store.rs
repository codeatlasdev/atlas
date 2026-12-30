//! The ref: `refs/atlas/board` on `origin`, one commit with no parent and one `board.json`, replaced by compare and
//! swap (`--force-with-lease`). Each clone keeps the copy it read last in [`LOCAL`].

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use atlas_core::sys::CommandExt as _;

use super::{Board, By, Refused, now, refused};
use crate::check::git::{self, run};

const REMOTE: &str = "refs/atlas/board";
const LOCAL: &str = "refs/atlas/remote/board";
/// A glob: a remote with no board is an empty fetch, not an error.
pub(crate) const FETCH_REFSPEC: &str = "+refs/atlas/board*:refs/atlas/remote/board*";
const FILE: &str = "board.json";
const MAX_BYTES: usize = 512 * 1024;
/// A copy read this recently is not asked for again.
const FRESH: Duration = Duration::from_secs(60);
const TRIES: u32 = 40;

fn common_dir(dir: &Path) -> Option<PathBuf> {
    let out = run(dir, &["rev-parse", "--git-common-dir"], None).ok()?;
    Some(dir.join(out.trim()))
}

/// The copy of the last fetch. A repository that never saw a board has an empty one.
pub fn read(dir: &Path) -> Result<Board, String> {
    let object = format!("{LOCAL}:{FILE}");
    match run(dir, &["cat-file", "blob", &object], None) {
        Ok(text) if text.len() <= MAX_BYTES => serde_json::from_str(&text)
            .map_err(|e| format!("the board of the repository cannot be read: {e}")),
        Ok(_) => Err("the board of the repository is larger than Atlas reads".into()),
        Err(e) => {
            if run(dir, &["rev-parse", "--verify", "--quiet", LOCAL], None).is_ok() {
                Err(format!("the board of the repository cannot be read: {e}"))
            } else {
                Ok(Board::default())
            }
        }
    }
}

/// Another command just asked the remote (the fetch of a landing).
pub(crate) fn fetched(dir: &Path) {
    if let Some(common) = common_dir(dir) {
        drop(File::create(common.join("atlas-board.fetched")));
        drop(std::fs::remove_file(common.join("atlas-board.err")));
    }
}

/// A fetch of the board that runs beside the caller's work and is left to finish alone when the caller will not wait.
pub struct Refresh {
    child: Option<Child>,
    /// What git said, kept so the next command within [`FRESH`] can say it too.
    said: Option<PathBuf>,
}

impl Refresh {
    pub fn start(dir: &Path) -> Self {
        let none = Self {
            child: None,
            said: None,
        };
        let Some(common) = common_dir(dir) else {
            return none;
        };
        let stamp = common.join("atlas-board.fetched");
        let said = common.join("atlas-board.err");
        let fresh = stamp
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < FRESH));
        if fresh {
            return Self {
                child: None,
                said: Some(said),
            };
        }
        if run(dir, &["config", "--get", "remote.origin.url"], None).is_err() {
            return none;
        }
        drop(File::create(&stamp));
        let stderr = File::create(&said).map_or_else(|_| Stdio::null(), Stdio::from);
        let mut command = fetch_command(dir);
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr);
        match command.spawn() {
            Ok(child) => Self {
                child: Some(child),
                said: Some(said),
            },
            Err(_) => none,
        }
    }

    /// Why the remote could not be asked; `None` when it answered or has not yet.
    pub fn wait(mut self, budget: Duration) -> Option<String> {
        if let Some(child) = &mut self.child {
            let until = Instant::now() + budget;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => return None,
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) if Instant::now() >= until => return None,
                    Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        }
        let text = std::fs::read_to_string(self.said?).ok()?;
        let line = text.lines().find(|l| !l.trim().is_empty())?;
        Some(super::clean(line))
    }
}

fn fetch_command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).no_window().args([
        "fetch",
        "--quiet",
        "--no-tags",
        "--prune",
        "origin",
        FETCH_REFSPEC,
    ]);
    for k in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        command.env_remove(k);
    }
    command
}

/// The commit of `board` with no parent: the ref never grows a history.
fn commit(dir: &Path, common: &Path, by: &By, board: &Board) -> Result<String, String> {
    let scratch = format!(
        "atlas-board.{}.{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let file = common.join(format!("{scratch}.json"));
    let index = common.join(format!("{scratch}.index"));
    let made = (|| {
        let text = serde_json::to_string(board).map_err(|e| e.to_string())?;
        std::fs::write(&file, text).map_err(|e| e.to_string())?;
        let blob = run(
            dir,
            &["hash-object", "-w", "--no-filters", &file.to_string_lossy()],
            None,
        )?;
        let cache = format!("100644,{},{FILE}", blob.trim());
        run(
            dir,
            &["update-index", "--add", "--cacheinfo", &cache],
            Some(&index),
        )?;
        let tree = run(dir, &["write-tree"], Some(&index))?;
        let name = format!(
            "user.name={}",
            if by.name.is_empty() {
                "atlas"
            } else {
                &by.name
            }
        );
        let email = format!(
            "user.email={}",
            if by.email.is_empty() {
                "atlas@localhost"
            } else {
                &by.email
            }
        );
        let id = git::run(
            dir,
            &[
                "-c",
                &name,
                "-c",
                &email,
                "commit-tree",
                tree.trim(),
                "-m",
                "atlas board",
            ],
            None,
        )?;
        Ok(id.trim().to_string())
    })();
    drop(std::fs::remove_file(file));
    drop(std::fs::remove_file(index));
    made
}

fn tip(dir: &Path) -> String {
    run(dir, &["rev-parse", "--verify", "--quiet", LOCAL], None)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Reads the board of the remote, changes it and writes it back only if nobody wrote in between; else again. `change`
/// runs once per try, on the board of that try.
pub(super) fn update<T>(
    dir: &Path,
    by: &By,
    mut change: impl FnMut(&mut Board) -> Result<T, Box<Refused>>,
) -> Result<T, Box<Refused>> {
    let fail = |code, message: String| refused(code, message, None);
    let common = common_dir(dir)
        .ok_or_else(|| fail("board.not_a_repository", "not a git repository".into()))?;
    let fetch = || {
        let out = fetch_command(dir)
            .output()
            .map_err(|e| fail("board.unreachable", e.to_string()))?;
        if out.status.success() {
            return Ok(());
        }
        Err(refused(
            "board.unreachable",
            format!(
                "the remote cannot be reached: {}",
                super::clean(&String::from_utf8_lossy(&out.stderr))
            ),
            Some("git fetch origin"),
        ))
    };
    let mut same = 0u32;
    let mut said = String::new();
    for attempt in 0..TRIES {
        // Two processes of one clone may meet on the lock of the local ref.
        if let Err(e) = fetch() {
            if attempt < 3 {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            return Err(e);
        }
        let old = tip(dir);
        let mut board = read(dir).map_err(|e| fail("board.unreadable", e))?;
        let answer = change(&mut board)?;
        board.bound(now());
        let new = commit(dir, &common, by, &board).map_err(|e| fail("board.git", e))?;
        let lease = format!("--force-with-lease={REMOTE}:{old}");
        let spec = format!("{new}:{REMOTE}");
        match run(
            dir,
            &["push", "--quiet", "--no-verify", &lease, "origin", &spec],
            None,
        ) {
            Ok(_) => {
                drop(run(dir, &["update-ref", LOCAL, &new], None));
                return Ok(answer);
            }
            Err(e) => said = e,
        }
        // Somebody wrote first (the ref moved) or is writing now (locked); a remote that keeps refusing the same
        // tip is a remote that forbids the ref.
        drop(fetch());
        same = if tip(dir) == old { same + 1 } else { 0 };
        if same >= 5 {
            break;
        }
        let jitter = u64::from(std::process::id() ^ (now() as u32)) % 40;
        std::thread::sleep(Duration::from_millis(20 + jitter * u64::from(same + 1)));
    }
    Err(refused(
        "board.refused",
        format!("the remote refused {REMOTE}: {}", super::clean(&said)),
        None,
    ))
}
