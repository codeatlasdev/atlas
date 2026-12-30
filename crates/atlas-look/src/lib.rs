//! How `atlas` looks in a terminal. Colour says what a thing is (something to type, good, needs you, broken) and never
//! says it alone: a mark or a word does too, so a pipe, `NO_COLOR` and a person who does not see colour lose nothing.
//!
//! No other crate writes escape codes for a person (rule `raw-escape`). Text comes from the catalogs of the caller.

mod color;
mod live;
mod logo;

use std::io::IsTerminal;
use std::sync::LazyLock;

pub use color::Depth;
pub use live::{Busy, Live, busy};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// No line is wider than this, whatever the terminal: a longer one is not read.
pub const WIDEST: usize = 100;

/// What a piece of text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// The name of the thing the line is about.
    Strong,
    /// What helps but can be skipped.
    Dim,
    /// Something to type.
    Accent,
    Good,
    /// Waits for a person, or soon a problem.
    Warn,
    Bad,
}

/// The sign in front of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Done,
    Failed,
    Needs,
    /// Running, somebody is at it.
    Live,
    Off,
    /// Where the person is.
    Here,
}

impl Mark {
    fn look(self) -> (&'static str, Tone) {
        match self {
            Mark::Done => ("✓", Tone::Good),
            Mark::Failed => ("✗", Tone::Bad),
            Mark::Needs => ("!", Tone::Warn),
            Mark::Live => ("●", Tone::Good),
            Mark::Off => ("○", Tone::Dim),
            Mark::Here => ("●", Tone::Accent),
        }
    }
}

/// One output: how many colours it shows and how wide it is.
#[derive(Clone, Copy, Debug)]
pub struct Out {
    pub depth: Depth,
    pub width: usize,
}

impl Out {
    pub fn stdout() -> Self {
        static OUT: LazyLock<Out> = LazyLock::new(|| Out::of(std::io::stdout().is_terminal()));
        *OUT
    }

    pub fn stderr() -> Self {
        static OUT: LazyLock<Out> = LazyLock::new(|| Out::of(std::io::stderr().is_terminal()));
        *OUT
    }

    /// Words and marks only.
    pub const fn plain() -> Self {
        Self {
            depth: Depth::None,
            width: WIDEST,
        }
    }

    fn of(terminal: bool) -> Self {
        let width = terminal
            .then(terminal_size::terminal_size)
            .flatten()
            .map_or(WIDEST, |(w, _)| usize::from(w.0).clamp(40, WIDEST));
        Self {
            depth: Depth::detect(terminal),
            width,
        }
    }

    pub fn paint(self, tone: Tone, text: &str) -> String {
        self.depth.paint(tone, text)
    }

    pub fn strong(self, text: &str) -> String {
        self.paint(Tone::Strong, text)
    }

    pub fn dim(self, text: &str) -> String {
        self.paint(Tone::Dim, text)
    }

    pub fn accent(self, text: &str) -> String {
        self.paint(Tone::Accent, text)
    }

    pub fn mark(self, mark: Mark) -> String {
        let (sign, tone) = mark.look();
        self.paint(tone, sign)
    }

    /// `  ✓ text`: one thing and its state.
    pub fn line(self, mark: Mark, text: &str) -> String {
        self.fit(&format!("  {} {text}", self.mark(mark)))
    }

    /// [`line`](Self::line) that is never cut: a sentence that may hold a path, an address or a command to copy.
    pub fn said(self, mark: Mark, text: &str) -> String {
        format!("  {} {text}", self.mark(mark))
    }

    /// `text` broken at spaces into lines of at most the width, each after `indent` spaces. A word longer than that
    /// (a path, an address) keeps its own line, whole.
    pub fn wrapped(self, indent: usize, text: &str) -> Vec<String> {
        let room = self.width.saturating_sub(indent);
        let mut lines: Vec<String> = Vec::new();
        let mut line = String::new();
        for word in text.split_whitespace() {
            if !line.is_empty() && cells(&line) + 1 + cells(word) > room {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
        lines
            .into_iter()
            .map(|l| format!("{}{l}", " ".repeat(indent)))
            .collect()
    }

    /// [`said`](Self::said) for a whole sentence: the lines after the first go under its words.
    pub fn told(self, mark: Mark, tone: Option<Tone>, text: &str) -> String {
        let paint = |line: &str| tone.map_or_else(|| line.to_string(), |t| self.paint(t, line));
        let lines = self.wrapped(4, text);
        let mut told = format!("  {} {}", self.mark(mark), paint(lines[0].trim_start()));
        for line in &lines[1..] {
            told.push_str(&format!("\n    {}", paint(line.trim_start())));
        }
        told
    }

    /// `    → command   why`: what to do now. The command is never cut: it is there to be copied.
    pub fn next(self, command: &str, why: &str) -> String {
        let line = format!("    {} {command}", self.accent("→"));
        if why.is_empty() {
            return line;
        }
        let whole = format!("{line}   {}", self.dim(why));
        if cells(&whole) <= self.width {
            whole
        } else {
            line
        }
    }

    /// Rows with their columns aligned, each after `indent` spaces, cut to the width.
    pub fn columns<R: AsRef<[String]>>(self, indent: usize, rows: &[R]) -> Vec<String> {
        let mut widths: Vec<usize> = Vec::new();
        for row in rows {
            let row = row.as_ref();
            for (i, cell) in row.iter().enumerate().take(row.len().saturating_sub(1)) {
                if widths.len() <= i {
                    widths.push(0);
                }
                widths[i] = widths[i].max(cells(cell));
            }
        }
        rows.iter()
            .map(|row| {
                let row = row.as_ref();
                let mut line = " ".repeat(indent);
                for (i, cell) in row.iter().enumerate() {
                    line.push_str(cell);
                    if i + 1 < row.len() {
                        line.push_str(&" ".repeat(widths[i] - cells(cell) + 3));
                    }
                }
                self.fit(line.trim_end())
            })
            .collect()
    }

    /// The Atlas globe with up to four lines beside it. Only the lines where there is no colour or no room.
    pub fn logo(self, beside: &[String]) -> String {
        logo::with(self, beside)
    }

    /// `line` cut to the width with `…`, its colours closed.
    pub fn fit(self, line: &str) -> String {
        if cells(line) <= self.width {
            return line.to_string();
        }
        let mut out = String::with_capacity(line.len());
        let mut used = 0;
        for (escape, piece) in pieces(line) {
            if escape {
                out.push_str(piece);
                continue;
            }
            for c in piece.chars() {
                let w = c.width().unwrap_or(0);
                if used + w > self.width - 1 {
                    out.push('…');
                    if self.depth != Depth::None {
                        out.push_str(color::RESET);
                    }
                    return out;
                }
                used += w;
                out.push(c);
            }
        }
        out
    }
}

/// `path` as a person reads it: what is under the home folder starts with `~`.
pub fn tilde(path: &std::path::Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    home.filter(|h| !h.is_empty())
        .and_then(|h| path.strip_prefix(h).ok().map(|rest| rest.to_path_buf()))
        .map_or_else(
            || path.display().to_string(),
            |rest| format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        )
}

/// `text` black on white whatever the theme and even without colour: a QR code a phone camera must read.
pub fn black_on_white(text: &str) -> String {
    format!("\x1b[30;47m{text}{}", color::RESET)
}

/// How many cells `text` takes on the screen, its colours not counted.
pub fn cells(text: &str) -> usize {
    pieces(text)
        .filter(|(escape, _)| !escape)
        .map(|(_, piece)| piece.width())
        .sum()
}

/// `text` in turns of colour codes (true) and words (false).
fn pieces(text: &str) -> impl Iterator<Item = (bool, &str)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let escape = rest.starts_with("\x1b[");
        let end = if escape {
            rest.find('m').map(|at| at + 1)
        } else {
            rest.find("\x1b[")
        }
        .unwrap_or(rest.len());
        let (piece, after) = rest.split_at(end);
        rest = after;
        Some((escape, piece))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Out = Out {
        depth: Depth::Full,
        width: 40,
    };

    fn words(text: &str) -> String {
        pieces(text)
            .filter(|(escape, _)| !escape)
            .map(|(_, p)| p)
            .collect()
    }

    #[test]
    fn a_pipe_gets_the_same_words_and_marks_with_no_escape_code() {
        let say = |out: Out| {
            [
                out.line(Mark::Failed, &out.strong("clippy")),
                out.next("atlas work check --resume", "repeats what failed"),
                out.columns(2, &[[out.accent("new"), "a worktree".into()]])
                    .concat(),
            ]
            .join("\n")
        };
        let plain = say(Out::plain());
        assert!(!plain.contains('\x1b'), "{plain:?}");
        let wide = Out { width: 100, ..FULL };
        assert_eq!(words(&say(wide)), plain);
        assert_ne!(say(wide), plain);
    }

    #[test]
    fn columns_line_up_when_a_cell_has_colour_or_a_wide_character() {
        let rows = [
            [FULL.accent("work"), "one".to_string()],
            ["日本".to_string(), "two".to_string()],
            ["deploy".to_string(), "three".to_string()],
        ];
        let at: Vec<usize> = FULL
            .columns(4, &rows)
            .iter()
            .zip(["one", "two", "three"])
            .map(|(line, word)| {
                let line = words(line);
                cells(&line[..line.find(word).unwrap()])
            })
            .collect();
        assert_eq!(at, [13, 13, 13]);
    }

    #[test]
    fn a_long_line_is_cut_to_the_width_and_does_not_leak_its_colour() {
        let cut = FULL.fit(&FULL.paint(Tone::Bad, &"é".repeat(60)));
        assert_eq!(cells(&cut), 40);
        assert!(cut.ends_with("…\x1b[0m"), "{cut:?}");
    }

    #[test]
    fn a_long_sentence_breaks_at_spaces_and_a_long_word_is_never_cut() {
        let long = "x".repeat(60);
        let lines = FULL.wrapped(
            4,
            &format!("one two three four five six seven eight {long} end"),
        );
        assert!(lines.iter().all(|l| l.starts_with("    ")));
        assert!(lines.iter().any(|l| l.trim() == long), "{lines:?}");
        assert!(
            lines
                .iter()
                .filter(|l| !l.contains('x'))
                .all(|l| cells(l) <= 40),
            "{lines:?}"
        );
    }

    #[test]
    fn a_command_to_copy_is_whole_even_when_its_reason_does_not_fit() {
        let command = "atlas work land fix/a-very-long-branch-name-of-somebody";
        let line = FULL.next(command, "ready to land");
        assert!(line.ends_with(command), "{line:?}");
    }

    #[test]
    fn the_logo_is_drawn_beside_its_lines_and_left_out_without_colour_or_room() {
        let beside = ["Atlas".to_string(), "Agents work here".to_string()];
        let drawn = FULL.logo(&beside);
        assert_eq!(drawn.lines().count(), 4);
        assert!(drawn.lines().next().unwrap().ends_with("Atlas"));
        assert!(drawn.contains("\x1b[38;2;"));
        for out in [
            Out::plain(),
            Out {
                depth: Depth::Full,
                width: 24,
            },
        ] {
            assert_eq!(words(&out.logo(&beside)), "  Atlas\n  Agents work here\n");
        }
    }
}
