//! What a later hostd needs to go on with an engine the keeper holds, beside the chat's record:
//!
//! * `engine.base.json`: the engine's epoch and the driver's state as the journal starts.
//! * `engine.<n>.out`: the engine's output exactly as it was read, written before anything of it is parsed.
//! * `engine.<n>.log`: how far that output was applied, what the person did in between, and each frame for the
//!   engine's input with how much of it went.
//!
//! The next driver is this state with the rest played on it in order, and nothing is read, applied or written twice.
//! Nothing is flushed to the disk: what a process wrote outlives the process. At the end of a turn the journal starts
//! over, so it never grows past one turn.

// Only a hostd with a keeper journals, and Windows has none.
#![cfg_attr(windows, allow(dead_code))]

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::aside::Asked;
use super::driver::{Answer, Message, Setting};
use super::record::Tell;

/// The least room offered to one read of the engine.
const CHUNK: usize = 64 * 1024;

pub(crate) type Shared = Arc<Mutex<Journal>>;

/// What hostd did to the driver.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum Input {
    Start(Vec<(Setting, String)>),
    /// A message as the record keeps it: pictures by hash. `carry` goes ahead of its text.
    Prompt(Message, Option<String>),
    Steer(Message),
    Tell(Tell),
    Stop(Option<String>),
    Answer {
        card: String,
        answer: Answer,
        by: String,
    },
    Set(Setting, String),
    Aside(Asked),
    AsideStop,
    Look,
}

#[derive(Debug, Serialize, Deserialize)]
enum Entry {
    /// The output up to this byte was applied.
    Line(u64),
    /// `at`: the byte of the output it came after.
    Did {
        n: u64,
        at: u64,
        input: Input,
    },
    Done(u64),
    Out {
        n: u64,
        frame: String,
    },
    /// A write of the frame starts. With no `Sent` after it, nobody knows whether its bytes went.
    Writing(u64),
    Sent {
        n: u64,
        bytes: usize,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct Base {
    r#gen: u64,
    epoch: u64,
    driver: Value,
}

/// The engine's output, on record as it is taken from its pipe.
#[cfg(unix)]
type Output = atlas_core::sys::MappedAppend;
#[cfg(windows)]
type Output = NoOutput;
#[cfg(windows)]
struct NoOutput;

/// `path` to go on from its first `len` bytes.
#[cfg(unix)]
fn output(path: &Path, len: usize) -> std::io::Result<Output> {
    let file = atlas_core::sys::owner_only(
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true),
    )
    .open(path)?;
    Output::new(file, len)
}
#[cfg(windows)]
fn output(_path: &Path, _len: usize) -> std::io::Result<Output> {
    Ok(NoOutput)
}

/// What `path` holds of output: up to the first zero.
fn written(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::BufReader::new(std::fs::File::open(path)?).read_until(0, &mut bytes)?;
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    Ok(bytes)
}

/// One step of the replay, in the order it first happened.
pub(crate) enum Step {
    /// A line of output; `applied`: it was, wholly.
    Line {
        line: String,
        end: u64,
        applied: bool,
    },
    Did {
        n: u64,
        input: Input,
        applied: bool,
    },
}

pub(crate) struct Journal {
    dir: PathBuf,
    base: Base,
    out: Output,
    log: std::fs::File,
    /// Output journaled and not yet given out as lines, and the byte of the file it starts at.
    pending: Vec<u8>,
    /// How much of `pending` was given out already: taken off when more is read, not line by line.
    taken: usize,
    at: u64,
    /// Inputs logged and not yet marked done.
    open: Vec<u64>,
    did: u64,
    /// Every frame of this journal, so that one replayed is not written again.
    frames: HashSet<String>,
    /// Frames not wholly written, with how much of each went.
    unsent: BTreeMap<u64, (String, usize)>,
    next_frame: u64,
    /// The frame being written now.
    writing: Option<u64>,
    /// A person's message was being written when hostd died: it is not sent again.
    unsure: bool,
}

fn base_file(dir: &Path) -> PathBuf {
    dir.join("engine.base.json")
}

fn files(dir: &Path, n: u64) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("engine.{n}.out")),
        dir.join(format!("engine.{n}.log")),
    )
}

fn append(path: &Path) -> std::io::Result<std::fs::File> {
    atlas_core::sys::owner_only(std::fs::OpenOptions::new().create(true).append(true)).open(path)
}

/// The most a write to a pipe takes whole or not at all (`PIPE_BUF`, the smallest of the systems).
const ATOMIC: usize = 512;

/// Whether the frame gives the engine words of the person: claude, omp and codex.
fn is_message(frame: &str) -> bool {
    let v: Value = serde_json::from_str(frame).unwrap_or_default();
    match v["method"].as_str() {
        // The turn of a side question names no message: asked twice it costs nothing, given up it never ends.
        Some("turn/start" | "turn/steer") => v["params"]["clientUserMessageId"].is_string(),
        Some("review/start" | "thread/compact/start") => true,
        _ => matches!(
            v["type"].as_str(),
            Some("user" | "prompt" | "steer" | "steer_subagent")
        ),
    }
}

#[cfg(unix)]
fn put(out: &mut Output, bytes: &[u8]) -> std::io::Result<()> {
    out.spare(bytes.len().max(1))?[..bytes.len()].copy_from_slice(bytes);
    out.advance(bytes.len());
    Ok(())
}
#[cfg(windows)]
fn put(_out: &mut Output, _bytes: &[u8]) -> std::io::Result<()> {
    Ok(())
}

fn line(entry: &Entry) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(entry).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// Whether the chat of `dir` has an engine a keeper may hold.
pub(crate) fn exists(dir: &Path) -> bool {
    base_file(dir).is_file()
}

pub(crate) fn remove(dir: &Path) {
    let _ = std::fs::remove_file(base_file(dir));
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("engine.") && name != "engine.pid" {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl Journal {
    /// A journal of its own for a process about to start.
    pub(crate) fn create(dir: &Path, epoch: u64, driver: Value) -> std::io::Result<Self> {
        remove(dir);
        Self::begin(
            dir,
            Base {
                r#gen: 0,
                epoch,
                driver,
            },
            Vec::new(),
            BTreeMap::new(),
            None,
        )
    }

    /// The files of `base.gen` and then the base that names them: a crash between leaves the one before.
    fn begin(
        dir: &Path,
        base: Base,
        pending: Vec<u8>,
        unsent: BTreeMap<u64, (String, usize)>,
        writing: Option<u64>,
    ) -> std::io::Result<Self> {
        let (out_path, log_path) = files(dir, base.r#gen);
        let _ = std::fs::remove_file(&out_path);
        let _ = std::fs::remove_file(&log_path);
        let mut out = output(&out_path, 0)?;
        let mut log = append(&log_path)?;
        put(&mut out, &pending)?;
        for (n, (frame, sent)) in &unsent {
            log.write_all(&line(&Entry::Out {
                n: *n,
                frame: frame.clone(),
            }))?;
            log.write_all(&line(&Entry::Sent {
                n: *n,
                bytes: *sent,
            }))?;
        }
        // Before the rename: a turn may end while the write of its message is not on record yet, and a hostd killed
        // here must not leave a journal that takes it for one never tried.
        if let Some(n) = writing {
            log.write_all(&line(&Entry::Writing(n)))?;
        }
        // Renamed into place and not flushed: a journal only has to outlive a process, and a flush here would be
        // waited for by the first word of every chat.
        let tmp = dir.join("engine.base.tmp");
        atlas_core::sys::owner_only(
            std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true),
        )
        .open(&tmp)?
        .write_all(&serde_json::to_vec(&base)?)?;
        std::fs::rename(&tmp, base_file(dir))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            out,
            log,
            pending,
            taken: 0,
            at: 0,
            open: Vec::new(),
            did: 0,
            unsure: false,
            writing,
            frames: unsent.values().map(|(f, _)| f.clone()).collect(),
            next_frame: unsent.keys().next_back().map_or(0, |n| n + 1),
            unsent,
            base,
        })
    }

    /// What was left, with the steps to replay on the driver's state.
    pub(crate) fn open(dir: &Path) -> Option<(Self, Value, VecDeque<Step>)> {
        let base: Base = serde_json::from_slice(&std::fs::read(base_file(dir)).ok()?).ok()?;
        let (out_path, log_path) = files(dir, base.r#gen);
        let output_read = written(&out_path).ok()?;
        let logged = std::fs::read(&log_path).ok()?;
        let (mut applied, mut dids, mut done) = (0, Vec::new(), HashSet::new());
        let (mut frames, mut unsent) = (HashSet::new(), BTreeMap::new());
        let (mut did, mut next_frame) = (0, 0);
        let mut writing = None;
        // A line cut by the death of hostd is the last, and is not one.
        for entry in logged
            .split(|b| *b == b'\n')
            .filter_map(|l| serde_json::from_slice(l).ok())
        {
            match entry {
                Entry::Line(end) => applied = end,
                Entry::Did { n, at, input } => {
                    did = did.max(n + 1);
                    dids.push((n, at, input));
                }
                Entry::Done(n) => {
                    done.insert(n);
                }
                Entry::Out { n, frame } => {
                    next_frame = next_frame.max(n + 1);
                    frames.insert(frame.clone());
                    unsent.insert(n, (frame, 0));
                }
                Entry::Writing(n) => writing = Some(n),
                Entry::Sent { n, bytes } => {
                    writing = None;
                    match unsent.get_mut(&n) {
                        Some((frame, _)) if bytes >= frame.len() => {
                            unsent.remove(&n);
                        }
                        Some((_, sent)) => *sent = bytes,
                        None => {}
                    }
                }
            }
        }
        let mut steps = VecDeque::new();
        let mut at = 0;
        let mut lines = output_read.split_inclusive(|b| *b == b'\n').peekable();
        let mut upto = |end: u64, at: &mut u64, steps: &mut VecDeque<Step>| {
            while let Some(next) =
                lines.next_if(|l| l.ends_with(b"\n") && *at + l.len() as u64 <= end)
            {
                *at += next.len() as u64;
                steps.push_back(Step::Line {
                    line: String::from_utf8_lossy(next).into_owned(),
                    end: *at,
                    applied: *at <= applied,
                });
            }
        };
        for (n, after, input) in dids {
            upto(after, &mut at, &mut steps);
            steps.push_back(Step::Did {
                n,
                input,
                applied: done.contains(&n),
            });
        }
        upto(applied, &mut at, &mut steps);
        // What was read and never applied comes out of `next_line`.
        let pending = output_read[at as usize..].to_vec();
        let driver = base.driver.clone();
        // The write that was under way may or may not have reached the engine. A message is not risked twice; anything
        // else answers or asks by an id the engine takes once.
        let mut torn = false;
        let unsure = writing.is_some_and(|n| {
            let message = unsent.get(&n).is_some_and(|(f, _)| is_message(f));
            if message && let Some((frame, _)) = unsent.remove(&n) {
                torn = frame.len() > ATOMIC;
            }
            message
        });
        let mut journal = Self {
            dir: dir.to_path_buf(),
            out: output(&out_path, output_read.len()).ok()?,
            log: append(&log_path).ok()?,
            pending,
            taken: 0,
            at,
            open: Vec::new(),
            did,
            frames,
            unsent,
            next_frame,
            writing: None,
            unsure,
            base,
        };
        // Part of a long frame may be in the engine's input: its line is ended, so the next one stands alone.
        if torn {
            journal.frame("\n");
        }
        Some((journal, driver, steps))
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.base.epoch
    }

    /// How often it has started over.
    pub(crate) fn r#gen(&self) -> u64 {
        self.base.r#gen
    }

    /// Names the input being applied, for the events it makes.
    pub(crate) fn key(&self, step: char, n: u64) -> String {
        format!("{}.{}.{step}{n}", self.base.epoch, self.base.r#gen)
    }

    /// Take output with `read` straight onto the record. No moment lies between the bytes leaving the pipe and their
    /// being kept, whatever kills hostd.
    #[cfg(unix)]
    pub(crate) fn fill(
        &mut self,
        read: impl FnOnce(&mut [u8]) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        self.pending.drain(..std::mem::take(&mut self.taken));
        let spare = self.out.spare(CHUNK)?;
        let n = read(spare)?;
        self.pending.extend_from_slice(&spare[..n]);
        self.out.advance(n);
        Ok(n)
    }

    /// The next whole line journaled, and the byte it ends at.
    pub(crate) fn next_line(&mut self) -> Option<(String, u64)> {
        let left = &self.pending[self.taken..];
        let n = left.iter().position(|b| *b == b'\n')? + 1;
        let line = String::from_utf8_lossy(&left[..n]).into_owned();
        self.taken += n;
        self.at += n as u64;
        Some((line, self.at))
    }

    fn log(&mut self, entry: &Entry) {
        if let Err(e) = self.log.write_all(&line(entry)) {
            // i18n-ignore: log
            eprintln!("atlas chat: cannot journal in {}: {e}", self.dir.display());
        }
    }

    pub(crate) fn applied(&mut self, end: u64) {
        self.log(&Entry::Line(end));
    }

    /// Log `input` before it is applied; [`Journal::done`] says it was.
    pub(crate) fn did(&mut self, input: Input) -> String {
        let n = self.did;
        self.did += 1;
        self.open.push(n);
        self.log(&Entry::Did {
            n,
            at: self.at,
            input,
        });
        self.key('c', n)
    }

    /// An input replayed and applied now.
    pub(crate) fn redone(&mut self, n: u64) {
        self.open.push(n);
    }

    pub(crate) fn done(&mut self) {
        for n in std::mem::take(&mut self.open) {
            self.log(&Entry::Done(n));
        }
    }

    /// A frame for the engine's input: its number, unless it was journaled already.
    pub(crate) fn frame(&mut self, frame: &str) -> Option<u64> {
        if !self.frames.insert(frame.to_string()) {
            return None;
        }
        let n = self.next_frame;
        self.next_frame += 1;
        self.log(&Entry::Out {
            n,
            frame: frame.to_string(),
        });
        self.unsent.insert(n, (frame.to_string(), 0));
        Some(n)
    }

    /// Whether a person's message was being written when the last hostd died.
    pub(crate) fn unsure(&self) -> bool {
        self.unsure
    }

    pub(crate) fn writing(&mut self, n: u64) {
        self.writing = Some(n);
        self.log(&Entry::Writing(n));
    }

    /// What is still to be written, oldest first.
    pub(crate) fn unsent(&self) -> Vec<u64> {
        self.unsent.keys().copied().collect()
    }

    /// The rest of frame `n`.
    pub(crate) fn rest(&self, n: u64) -> Option<(Vec<u8>, usize)> {
        let (frame, sent) = self.unsent.get(&n)?;
        Some((frame.as_bytes()[*sent..].to_vec(), *sent))
    }

    /// `bytes` of frame `n` have gone.
    pub(crate) fn sent(&mut self, n: u64, bytes: usize) {
        self.writing = None;
        self.log(&Entry::Sent { n, bytes });
        if let Some((frame, sent)) = self.unsent.get_mut(&n) {
            *sent = bytes;
            if bytes >= frame.len() {
                self.unsent.remove(&n);
            }
        }
    }

    /// The turn is over and the driver holds all of it: start over from `driver`.
    pub(crate) fn checkpoint(&mut self, driver: Value) {
        let base = Base {
            r#gen: self.base.r#gen + 1,
            epoch: self.base.epoch,
            driver,
        };
        let old = files(&self.dir, self.base.r#gen);
        let pending = self.pending.split_off(std::mem::take(&mut self.taken));
        let writing = self.writing.filter(|n| self.unsent.contains_key(n));
        match Self::begin(
            &self.dir,
            base,
            pending.clone(),
            self.unsent.clone(),
            writing,
        ) {
            Ok(next) => {
                *self = next;
                let _ = std::fs::remove_file(old.0);
                let _ = std::fs::remove_file(old.1);
            }
            Err(e) => {
                self.pending = pending;
                // i18n-ignore: log
                eprintln!("atlas chat: cannot start over {}: {e}", self.dir.display());
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::json;

    use super::*;

    /// hostd may be killed at any moment of it: whoever reads the journal then must see that the message was being
    /// written, or the person's words are given to the engine twice.
    #[test]
    fn a_message_being_written_is_never_taken_for_untried_while_the_journal_starts_over() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::create(tmp.path(), 1, json!({})).unwrap();
        let n = journal
            .frame("{\"type\":\"user\",\"message\":\"go\"}\n")
            .unwrap();
        journal.writing(n);
        let over = AtomicBool::new(false);
        let untried = std::thread::scope(|s| {
            let reader = s.spawn(|| {
                let (mut read, mut untried) = (0, 0);
                while !over.load(Ordering::Relaxed) {
                    // `None`: its files went while it was read, which no successor of a dead hostd meets.
                    if let Some((left, ..)) = Journal::open(tmp.path()) {
                        read += 1;
                        untried += usize::from(!left.unsure());
                    }
                }
                assert!(read > 0);
                untried
            });
            for _ in 0..3000 {
                journal.checkpoint(json!({}));
            }
            over.store(true, Ordering::Relaxed);
            reader.join().unwrap()
        });
        assert_eq!(untried, 0);
    }
}
