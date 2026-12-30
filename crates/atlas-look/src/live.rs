//! Lines that live while something slow runs: drawn again in place on stderr, only on a terminal, and nothing of them
//! is left behind.

use std::io::{IsTerminal, Write};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{Mark, Out};

/// How long something runs before it is worth a line: what answers at once never flickers one.
const QUIET: Duration = Duration::from_millis(400);

/// The living lines of one command. Erased when dropped.
#[derive(Debug)]
pub struct Live {
    out: Out,
    on: bool,
    drawn: usize,
}

impl Live {
    pub fn stderr() -> Self {
        let terminal =
            std::io::stderr().is_terminal() && std::env::var_os("TERM").is_none_or(|t| t != "dumb");
        #[cfg(windows)]
        let terminal = terminal && anstyle_query::windows::enable_ansi_colors() != Some(false);
        Self {
            out: Out::stderr(),
            on: terminal,
            drawn: 0,
        }
    }

    /// Whether anything is drawn at all.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Replaces what was drawn with `lines`, each cut to the width.
    pub fn draw<S: AsRef<str>>(&mut self, lines: &[S]) {
        if !self.on {
            return;
        }
        let mut text = self.erase();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                text.push('\n');
            }
            text.push_str(&self.out.fit(line.as_ref()));
        }
        self.drawn = lines.len();
        write(&text);
    }

    /// Takes the lines away, so that something that stays can be printed.
    pub fn clear(&mut self) {
        if self.drawn > 0 {
            let text = self.erase();
            write(&text);
        }
    }

    /// Back to the start of the first drawn line, and everything from there gone.
    fn erase(&mut self) -> String {
        match std::mem::take(&mut self.drawn) {
            0 => String::new(),
            1 => "\r\x1b[J".into(),
            n => format!("\r\x1b[{}A\x1b[J", n - 1),
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.clear();
    }
}

fn write(text: &str) {
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(text.as_bytes());
    let _ = err.flush();
}

/// `● text   12 s` on stderr until the guard is dropped.
#[must_use = "the line goes when the guard does"]
#[derive(Debug)]
pub struct Busy {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

pub fn busy(text: String) -> Busy {
    let mut live = Live::stderr();
    if !live.on() {
        return Busy {
            stop: None,
            thread: None,
        };
    }
    let (stop, stopped) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let since = Instant::now();
        let mut wait = QUIET;
        while stopped.recv_timeout(wait) == Err(mpsc::RecvTimeoutError::Timeout) {
            let out = live.out;
            let age = out.dim(&format!("{} s", since.elapsed().as_secs()));
            live.draw(&[format!("  {} {text}   {age}", out.mark(Mark::Live))]);
            wait = Duration::from_secs(1);
        }
    });
    Busy {
        stop: Some(stop),
        thread: Some(thread),
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            // The thread erases its line as it ends.
            let _ = thread.join();
        }
    }
}
