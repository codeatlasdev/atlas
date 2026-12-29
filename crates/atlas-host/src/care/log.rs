//! `hostd.log` with a size limit, where a line that repeats is counted and not written again.
//!
//! The daemon's stdout and stderr go through a pipe to one thread that writes the file ([`capture`]), so this holds
//! for every line, also the ones macOS or a forked child prints. The file is cut in place (never renamed): the
//! service manager and the supervisor keep appending to the same file. Writing it never fails the daemon: with a full
//! disk the lines are lost and the terminals go on.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use atlas_core::fs::{Mode, write_atomic};
use atlas_core::sys::output::Output;

/// The most `hostd.log` holds; the part before it is in `hostd.log.1`, of the same size at most.
pub const MAX_BYTES: u64 = 4 << 20;
/// A longer line is cut.
const MAX_LINE: usize = 8 << 10;
/// Different lines whose repeats are being counted.
const REMEMBERED: usize = 512;
/// How long repeats are counted before the count is written.
const COUNT_FOR: Duration = Duration::from_secs(600);

struct Repeats {
    more: u64,
    since: Instant,
    line: String,
}

/// The one writer of the log.
pub struct Sink {
    path: PathBuf,
    file: File,
    seen: HashMap<u64, Repeats>,
    looked: Instant,
}

/// Lines macOS prints as `name(pid) MallocStackLogging: …` are one line whatever the process.
fn key(line: &str) -> u64 {
    let same = line
        .find("MallocStackLogging")
        .map_or(line, |at| &line[at..]);
    let mut h = DefaultHasher::new();
    same.hash(&mut h);
    h.finish()
}

/// Keep the newest half of a log over its limit in `<log>.1`, from the start of a line, and empty it.
pub fn cut(path: &Path, limit: u64) -> std::io::Result<()> {
    let Ok(mut file) = File::open(path) else {
        return Ok(());
    };
    let len = file.metadata()?.len();
    if len <= limit {
        return Ok(());
    }
    let keep = len.min(MAX_BYTES / 2);
    file.seek(SeekFrom::Start(len - keep))?;
    let mut tail = Vec::with_capacity(keep as usize);
    file.take(keep).read_to_end(&mut tail)?;
    let from = if keep == len {
        0
    } else {
        tail.iter().position(|b| *b == b'\n').map_or(0, |n| n + 1)
    };
    let mut old = path.as_os_str().to_owned();
    old.push(".1");
    write_atomic(Path::new(&old), &tail[from..], Mode::OwnerOnly)?;
    OpenOptions::new().write(true).open(path)?.set_len(0)
}

impl Sink {
    /// Open the log at `path` for appending, cutting it first when it is already over its limit.
    pub fn open(path: &Path) -> std::io::Result<Sink> {
        cut(path, MAX_BYTES)?;
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Sink {
            path: path.to_path_buf(),
            file,
            seen: HashMap::new(),
            looked: Instant::now(),
        })
    }

    pub fn line(&mut self, line: &str, now: Instant) {
        if now.saturating_duration_since(self.looked) >= COUNT_FOR / 10 {
            self.looked = now;
            self.counted(now, COUNT_FOR);
        }
        let key = key(line);
        if let Some(r) = self.seen.get_mut(&key) {
            r.more += 1;
            return;
        }
        if self.seen.len() >= REMEMBERED {
            self.flush();
        }
        let repeats = Repeats {
            more: 0,
            since: now,
            line: line.to_string(),
        };
        self.seen.insert(key, repeats);
        self.write(line);
    }

    /// Write the counts of the lines first seen `age` ago or more, and forget them.
    fn counted(&mut self, now: Instant, age: Duration) {
        let mut done = Vec::new();
        self.seen.retain(|_, r| {
            let keep = now.saturating_duration_since(r.since) < age;
            if !keep && r.more > 0 {
                done.push((r.since, r.more, std::mem::take(&mut r.line)));
            }
            keep
        });
        done.sort_by_key(|d| d.0);
        for (_, more, line) in done {
            // i18n-ignore: log
            self.write(&format!("atlas hostd: {more} more times: {line}"));
        }
    }

    /// Write every count now.
    pub fn flush(&mut self) {
        self.counted(Instant::now(), Duration::ZERO);
    }

    fn write(&mut self, line: &str) {
        let len = self.file.metadata().map_or(0, |m| m.len());
        if len + line.len() as u64 + 1 > MAX_BYTES {
            let _ = cut(&self.path, 0);
        }
        let mut out = Vec::with_capacity(line.len() + 1);
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
        let _ = self.file.write_all(&out);
    }
}

/// This process's output going through the [`Sink`].
pub struct Capture {
    output: Output,
    done: mpsc::Receiver<()>,
}

/// When stderr is `log` (how every launcher starts hostd), put the sink in front of it. A terminal or a test's pipe
/// is left alone.
pub fn capture(log: &Path) -> Option<Capture> {
    cut(log, MAX_BYTES).ok()?;
    let ours = atlas_core::sys::file_identity(&File::open(log).ok()?)?;
    if atlas_core::sys::output::stderr_identity() != Some(ours) {
        return None;
    }
    let mut sink = Sink::open(log).ok()?;
    let (read, write) = std::io::pipe().ok()?;
    let (finished, done) = mpsc::channel();
    // i18n-ignore: thread name
    std::thread::Builder::new()
        .name("hostd-log".into())
        .spawn(move || {
            let mut read = BufReader::new(read);
            let mut line = Vec::new();
            loop {
                line.clear();
                match (&mut read)
                    .take(MAX_LINE as u64)
                    .read_until(b'\n', &mut line)
                {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                sink.line(&String::from_utf8_lossy(&line), Instant::now());
            }
            sink.flush();
            let _ = finished.send(());
        })
        .ok()?;
    let output = atlas_core::sys::output::redirect(&write).ok()?;
    Some(Capture { output, done })
}

impl Capture {
    /// Give the file back and write what is still in the pipe. A child that holds the pipe is not waited for long.
    pub fn finish(self) {
        self.output.restore();
        let _ = self.done.recv_timeout(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(dir: &Path) -> (u64, u64) {
        let len = |n: &str| std::fs::metadata(dir.join(n)).map_or(0, |m| m.len());
        (len("hostd.log"), len("hostd.log.1"))
    }

    #[test]
    fn a_hundred_thousand_equal_lines_take_less_than_a_kilobyte() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Sink::open(&d.path().join("hostd.log")).unwrap();
        let now = Instant::now();
        for _ in 0..100_000 {
            s.line("atlas crew: crewmate x skipped, unreadable: nope", now);
        }
        s.flush();
        let text = std::fs::read_to_string(d.path().join("hostd.log")).unwrap();
        assert!(text.len() < 1024, "{} bytes", text.len());
        assert!(text.contains("99999"), "the count is kept: {text}");
    }

    /// Two lines taking turns are still two lines, and macOS's own differ only by the process that printed them.
    #[test]
    fn lines_that_take_turns_or_differ_only_by_pid_are_counted_too() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Sink::open(&d.path().join("hostd.log")).unwrap();
        let now = Instant::now();
        for pid in 0..50_000 {
            s.line("a", now);
            s.line(
                &format!("atlas({pid}) MallocStackLogging: can't turn off malloc stack logging"),
                now,
            );
        }
        s.flush();
        let len = sizes(d.path()).0;
        assert!(len < 1024, "{len} bytes");
    }

    #[test]
    fn the_log_never_passes_its_limit_and_keeps_the_newest_lines() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Sink::open(&d.path().join("hostd.log")).unwrap();
        let now = Instant::now();
        let pad = "p".repeat(1000);
        for n in 0..10_000 {
            s.line(&format!("{n} {pad}"), now);
        }
        let (log, old) = sizes(d.path());
        assert!(log <= MAX_BYTES && old <= MAX_BYTES, "{log} + {old}");
        let text = std::fs::read_to_string(d.path().join("hostd.log")).unwrap();
        assert!(text.contains("\n9999 "), "the newest line is there");
    }

    /// The owner's was 52 MB (2026-12-28).
    #[test]
    fn a_log_already_over_its_limit_is_cut_when_it_is_opened() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hostd.log");
        let mut big = "old\n".repeat(4 << 20);
        big.push_str("the last words\n");
        std::fs::write(&p, &big).unwrap();
        Sink::open(&p).unwrap();
        let (log, old) = sizes(d.path());
        assert!(log + old <= MAX_BYTES, "{log} + {old}");
        let kept = std::fs::read_to_string(d.path().join("hostd.log.1")).unwrap();
        assert!(kept.ends_with("the last words\n"));
        assert!(kept.starts_with("old\n"), "cut on a line");
    }
}
