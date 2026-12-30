//! A small shell reader, enough for the guard: it splits a command line into simple commands, removes quoting, collects
//! the files a command redirects into, and reads inside `$(…)` and backticks. It is not a shell: variables,
//! substitutions and globs are left as written, which the callers treat as "cannot tell".

#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Segment {
    /// The command and its arguments, quotes removed.
    pub words: Vec<String>,
    /// Files this command writes with `>`, `>>`, `>|`, `&>`, `N>`.
    pub writes: Vec<String>,
    /// What the command line itself puts on its stdin: a heredoc body or a here-string.
    pub stdin: Option<String>,
    /// Its stdout is piped into the next command.
    pub piped: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Redirect {
    None,
    Write,
    Skip,
    Heredoc,
    Herestring,
    DupFd,
}

const MAX_DEPTH: usize = 4;

/// Index of the `)` closing the `(` before `from`, honoring quotes; the length when unclosed.
pub(super) fn close_paren(src: &[u8], from: usize) -> usize {
    let mut depth = 1;
    let mut i = from;
    while i < src.len() {
        match src[i] {
            b'\\' => i += 1,
            b'\'' => i = find(src, i + 1, b'\''),
            b'"' => {
                i += 1;
                while i < src.len() && src[i] != b'"' {
                    if src[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    src.len()
}

/// Where `byte` is at or after `from`, or the length.
fn find(src: &[u8], from: usize, byte: u8) -> usize {
    src.get(from..)
        .and_then(|rest| rest.iter().position(|&c| c == byte))
        .map_or(src.len(), |at| from + at)
}

struct Heredoc {
    tag: Vec<u8>,
    strip: bool,
    /// Index of the segment that asked for it.
    of: Option<usize>,
}

struct Reader {
    out: Vec<Segment>,
    segment: Segment,
    cur: Vec<u8>,
    has: bool,
    mode: Redirect,
    strip: bool,
    heredocs: Vec<Heredoc>,
    depth: usize,
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

impl Reader {
    fn push(&mut self, bytes: &[u8]) {
        self.cur.extend_from_slice(bytes);
        self.has = true;
    }

    fn word(&mut self) {
        if !self.has {
            return;
        }
        let word = std::mem::take(&mut self.cur);
        match self.mode {
            Redirect::Write => self.segment.writes.push(text(&word)),
            Redirect::DupFd => {
                let digits = word.strip_suffix(b"-").unwrap_or(&word);
                let fd =
                    word == b"-" || (!digits.is_empty() && digits.iter().all(u8::is_ascii_digit));
                if !fd {
                    self.segment.writes.push(text(&word));
                }
            }
            Redirect::Heredoc => self.heredocs.push(Heredoc {
                tag: word,
                strip: self.strip,
                of: None,
            }),
            Redirect::Herestring => self.segment.stdin = Some(text(&word)),
            Redirect::Skip => {}
            Redirect::None => self.segment.words.push(text(&word)),
        }
        self.mode = Redirect::None;
        self.has = false;
    }

    fn end(&mut self, piped: bool) {
        self.word();
        let mut segment = std::mem::take(&mut self.segment);
        segment.piped = piped;
        let kept = !segment.words.is_empty() || !segment.writes.is_empty();
        // A dropped segment's heredocs stay unclaimed: its body is skipped all the same.
        for h in &mut self.heredocs {
            if h.of.is_none() && kept {
                h.of = Some(self.out.len());
            }
        }
        if kept {
            self.out.push(segment);
        }
    }

    /// The word keeps the substitution's text, so a target built from it is seen as unresolved.
    fn nested(&mut self, inner: &[u8]) {
        let segments = read(inner, self.depth + 1);
        self.out.extend(segments);
        self.cur.extend_from_slice(b"$(");
        self.cur.extend_from_slice(inner);
        self.push(b")");
    }

    /// The substitution starting at `i` (`$(` or a backtick), if any: reads it and returns its last index.
    fn substitution(&mut self, src: &[u8], i: usize) -> Option<usize> {
        if src[i] == b'$' && src.get(i + 1) == Some(&b'(') {
            let close = close_paren(src, i + 2);
            self.nested(&src[i + 2..close]);
            Some(close)
        } else if src[i] == b'`' {
            let close = find(src, i + 1, b'`');
            self.nested(&src[i + 1..close]);
            Some(close)
        } else {
            None
        }
    }
}

fn read(src: &[u8], depth: usize) -> Vec<Segment> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    let mut r = Reader {
        out: Vec::new(),
        segment: Segment::default(),
        cur: Vec::new(),
        has: false,
        mode: Redirect::None,
        strip: false,
        heredocs: Vec::new(),
        depth,
    };
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        let next = src.get(i + 1).copied();
        match c {
            b'\\' => {
                if let Some(n) = next {
                    if n != b'\n' {
                        r.push(&[n]);
                    }
                    i += 1;
                }
            }
            b'\'' => {
                let close = find(src, i + 1, b'\'');
                r.push(&src[i + 1..close]);
                i = close;
            }
            b'"' => {
                r.has = true;
                i += 1;
                while i < src.len() && src[i] != b'"' {
                    if src[i] == b'\\' && i + 1 < src.len() {
                        i += 1;
                        r.cur.push(src[i]);
                    } else if let Some(close) = r.substitution(src, i) {
                        i = close;
                    } else {
                        r.cur.push(src[i]);
                    }
                    i += 1;
                }
            }
            b'$' | b'`' => match r.substitution(src, i) {
                Some(close) => i = close,
                None => r.push(&[c]),
            },
            b'#' if !r.has => {
                i = find(src, i, b'\n');
                continue;
            }
            b'>' | b'<' => i = redirect(&mut r, src, i),
            b'&' if next == Some(b'>') => i = redirect(&mut r, src, i),
            b'\n' => {
                r.end(false);
                // A heredoc body is not part of this command line: it is the stdin of the command that asked for it.
                for h in std::mem::take(&mut r.heredocs) {
                    let mut body = Vec::new();
                    let mut pos = i + 1;
                    while pos < src.len() {
                        let nl = find(src, pos, b'\n');
                        let mut line = &src[pos..nl];
                        pos = (nl + 1).min(src.len());
                        if h.strip {
                            while let Some(rest) = line.strip_prefix(b"\t") {
                                line = rest;
                            }
                        }
                        if line == h.tag {
                            break;
                        }
                        body.push(text(line));
                    }
                    if let Some(segment) = h.of.and_then(|at| r.out.get_mut(at)) {
                        segment.stdin = Some(body.join("\n"));
                    }
                    i = pos.saturating_sub(1).max(i);
                }
            }
            b';' | b'|' | b'&' | b'(' | b')' => {
                r.end(c == b'|' && next != Some(b'|'));
                if (c == b'&' || c == b'|') && next == Some(c) {
                    i += 1;
                }
            }
            b' ' | b'\t' | b'\r' => r.word(),
            _ => r.push(&[c]),
        }
        i += 1;
    }
    r.end(false);
    r.out
}

/// A `<`, `>` or `&>` at `i`: sets what the next word is for, and returns the last index of the operator.
fn redirect(r: &mut Reader, src: &[u8], mut i: usize) -> usize {
    let c = src[i];
    let next = src.get(i + 1).copied();
    if next == Some(b'(') {
        return i; // process substitution: `(` ends the word
    }
    if r.has
        && r.mode == Redirect::None
        && !r.cur.is_empty()
        && r.cur.iter().all(u8::is_ascii_digit)
    {
        r.cur.clear();
        r.has = false;
    } else {
        r.word();
    }
    if c == b'<' {
        if src[i..].starts_with(b"<<<") {
            r.mode = Redirect::Herestring;
            i += 2;
        } else if next == Some(b'<') {
            r.mode = Redirect::Heredoc;
            r.strip = src.get(i + 2) == Some(&b'-');
            i += if r.strip { 2 } else { 1 };
        } else {
            r.mode = Redirect::Skip;
        }
    } else {
        if c == b'&' {
            i += 1;
        }
        if matches!(src.get(i + 1), Some(b'>' | b'|')) {
            i += 1;
        }
        if src.get(i + 1) == Some(&b'&') {
            r.mode = Redirect::DupFd;
            i += 1;
        } else {
            r.mode = Redirect::Write;
        }
    }
    i
}

pub(super) fn parse(src: &str) -> Vec<Segment> {
    read(src.as_bytes(), 0)
}
