//! Code the guard cannot run but can read: the `-c` / `-e` string of `python`, `node`, `perl`, `ruby`, and the cells of
//! omp's `eval` tool. It is not an interpreter. It reads the string literals and decides three things:
//!   1. a literal that parses as a command of a guarded program ("git push origin main") is decided as bash;
//!   2. adjacent literals ("git", "-C", "/x", "clean") are an argv and decided as a command;
//!   3. a literal that names a path in a call that deletes, moves or writes is decided like the same path in `rm` or `>`.
//!
//! Interpolations (`{x}`, `${x}`, `#{x}`) are read as shell variables: unknown, as in bash.

use regex::Regex;
use std::sync::LazyLock;

use super::{Lang, Verdict};

pub(super) trait Hooks {
    /// A string literal that may be a command line.
    fn shell(&self, text: &str) -> Verdict;
    /// Adjacent string literals: an argv.
    fn words(&self, words: Vec<String>) -> Verdict;
    /// A path the code writes.
    fn write(&self, path: &str) -> Verdict;
    /// A path the code deletes or moves.
    fn delete(&self, path: &str) -> Verdict;
}

struct Lit {
    text: String,
    start: usize,
    end: usize,
}

/// The balanced `{…}` starting at `open`, as the index after its `}`.
fn skip_braces(code: &[u8], open: usize) -> usize {
    let mut depth = 0;
    for (i, c) in code.iter().enumerate().skip(open) {
        if *c == b'{' {
            depth += 1;
        } else if *c == b'}' {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
    }
    code.len()
}

/// Up to two string prefix letters (`r`, `rb`, `f`) right before the quote at `at`.
fn prefix(code: &[u8], at: usize) -> &[u8] {
    let n = code[..at]
        .iter()
        .rev()
        .take_while(|c| b"rRbBuUfF".contains(c))
        .count();
    let word_before =
        at > n && (code[at - n - 1].is_ascii_alphanumeric() || code[at - n - 1] == b'_');
    if n == 0 || n > 2 || word_before {
        &[]
    } else {
        &code[at - n..at]
    }
}

fn line_end(code: &[u8], from: usize) -> usize {
    code[from..]
        .iter()
        .position(|&c| c == b'\n')
        .map_or(code.len(), |p| from + p)
}

fn scan(code: &[u8], lang: &Lang) -> Vec<Lit> {
    let js = *lang == Lang::Js;
    let mut lits = Vec::new();
    let mut i = 0;
    while i < code.len() {
        let c = code[i];
        let rest = &code[i..];
        if (!js && c == b'#') || (js && rest.starts_with(b"//")) {
            i = line_end(code, i);
        } else if js && rest.starts_with(b"/*") {
            let close = code[i + 2..].windows(2).position(|w| w == b"*/");
            i = close.map_or(code.len(), |p| i + 2 + p + 2);
        } else if matches!(c, b'"' | b'\'' | b'`') {
            let prefix = if *lang == Lang::Py {
                prefix(code, i)
            } else {
                &[]
            };
            let raw = prefix.iter().any(|c| c.eq_ignore_ascii_case(&b'r'));
            let fstring = prefix.iter().any(|c| c.eq_ignore_ascii_case(&b'f'));
            let triple = [c, c, c];
            let quote: &[u8] = if *lang == Lang::Py && c != b'`' && rest.starts_with(&triple) {
                &triple
            } else {
                &triple[..1]
            };
            let mut text = Vec::new();
            let mut j = i + quote.len();
            while j < code.len() && !code[j..].starts_with(quote) {
                let d = code[j];
                let next = code.get(j + 1).copied();
                if d == b'\\'
                    && let Some(n) = next
                {
                    if raw {
                        text.extend_from_slice(&[d, n]);
                    } else {
                        text.push(match n {
                            b'n' => b'\n',
                            b't' => b'\t',
                            n => n,
                        });
                    }
                    j += 2;
                } else if (c == b'`' && d == b'$' && next == Some(b'{'))
                    || (*lang == Lang::Ruby && c == b'"' && d == b'#' && next == Some(b'{'))
                {
                    text.extend_from_slice(b"$V");
                    j = skip_braces(code, j + 1);
                } else if fstring && d == b'{' {
                    if next == Some(b'{') {
                        text.push(b'{');
                        j += 2;
                    } else {
                        text.extend_from_slice(b"$V");
                        j = skip_braces(code, j);
                    }
                } else {
                    text.push(d);
                    j += 1;
                }
            }
            let end = code.len().min(j + quote.len());
            lits.push(Lit {
                text: String::from_utf8_lossy(&text).into_owned(),
                start: i,
                end,
            });
            i = end;
        } else {
            i += 1;
        }
    }
    lits
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Delete,
    Write,
    Copy,
    Open,
}

fn call_kind(name: &str) -> Option<Kind> {
    Some(match name {
        "rmtree" | "remove_tree" | "rmSync" | "rmdirSync" | "unlinkSync" | "unlink" | "rmdir"
        | "removedirs" | "remove" | "removeSync" | "rename" | "renameSync" | "rm_rf" | "rm_r"
        | "rm_f" | "rm" | "mv" | "move" | "trash" | "truncate" | "send2trash" | "chmod"
        | "chown" | "chmodSync" | "chownSync" | "shred" => Kind::Delete,
        "writeFile" | "writeFileSync" | "appendFile" | "appendFileSync" | "write"
        | "write_text" | "write_bytes" | "mkdir" | "mkdirSync" | "makedirs" | "touch"
        | "createWriteStream" => Kind::Write,
        "copyFile" | "copyFileSync" | "cp" | "cpSync" | "copy" | "copy2" | "copyfile"
        | "copytree" | "symlink" | "symlinkSync" | "link" => Kind::Copy,
        "open" | "openSync" => Kind::Open,
        _ => return None,
    })
}

/// Methods of `pathlib.Path`: the path is in the `Path(...)` the call hangs off.
fn path_method(name: &str) -> Option<Kind> {
    Some(match name {
        "write_text" | "write_bytes" | "touch" | "mkdir" => Kind::Write,
        "unlink" | "rmdir" | "rename" | "replace" => Kind::Delete,
        "open" => Kind::Open,
        _ => return None,
    })
}

// The patterns are constants: a failure to build one is a bug the tests catch.
static PATHLIKE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"^(?:/|~|\.\.?/|[A-Za-z]:[\\/])|^[^\s:*?"'<>|]+/\S*$"#).ok());
static URL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").ok());
static SHELL_CALL: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?:\b(?:sh|system|exec\w*|spawn\w*|run|call|check_output|check_call|popen|Popen)\s*\(?\s*|\$)[rRbBuUfF]{0,2}$").ok()
});

fn matches(re: &LazyLock<Option<Regex>>, text: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(text))
}

fn write_mode(mode: &str) -> bool {
    let flags = |s: &str| s.chars().all(|c| c == 'b' || c == 't' || c == '+');
    match mode.chars().next() {
        Some('w' | 'a' | 'x') => flags(&mode[1..]),
        Some('r') => {
            let rest = mode[1..].trim_start_matches(['b', 't']);
            rest.strip_prefix('+')
                .is_some_and(|r| r.chars().all(|c| c == 'b' || c == 't'))
        }
        _ => false,
    }
}

/// The index after the `)` that closes the call opened at `open`, literals skipped.
fn extent(code: &[u8], lits: &[Lit], open: usize) -> usize {
    let mut depth = 0;
    let mut i = open;
    while i < code.len() {
        if let Ok(k) = lits.binary_search_by_key(&i, |l| l.start) {
            i = lits[k].end.max(i + 1);
            continue;
        }
        if code[i] == b'(' {
            depth += 1;
        } else if code[i] == b')' {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    code.len()
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

/// The literals handed to the call whose argument list starts at `open`: its parentheses, or the rest of the line.
fn arguments<'a>(code: &[u8], lits: &'a [Lit], open: usize, paren: bool) -> &'a [Lit] {
    let end = if paren {
        extent(code, lits, open)
    } else {
        line_end(code, open)
    };
    let from = lits.partition_point(|l| l.start < open);
    let n = lits[from..].iter().take_while(|l| l.end <= end).count();
    &lits[from..from + n]
}

pub(super) fn verdict(source: &str, lang: &Lang, hooks: &dyn Hooks) -> Verdict {
    let lits = scan(source.as_bytes(), lang);
    command_lines(source, &lits, hooks)
        .or_else(|| argv_runs(source, &lits, hooks))
        .or_else(|| file_calls(source, &lits, hooks))
}

/// Literals that are command lines. A multi-line one is data (a document being written) unless it is handed to a shell
/// call.
fn command_lines(source: &str, lits: &[Lit], hooks: &dyn Hooks) -> Verdict {
    for l in lits {
        if l.text.trim().is_empty() {
            continue;
        }
        if l.text.contains('\n') {
            let mut from = l.start.saturating_sub(40);
            while !source.is_char_boundary(from) {
                from += 1;
            }
            if !matches(&SHELL_CALL, &source[from..l.start]) {
                continue;
            }
        }
        if let v @ Some(_) = hooks.shell(&l.text) {
            return v;
        }
    }
    None
}

/// Adjacent literals: `"git", "-C", "/x", "clean"`.
fn argv_runs(source: &str, lits: &[Lit], hooks: &dyn Hooks) -> Verdict {
    let mut k = 0;
    while k < lits.len() {
        let mut e = k;
        while e + 1 < lits.len() && source[lits[e].end..lits[e + 1].start].trim() == "," {
            e += 1;
        }
        if e > k {
            let words = lits[k..=e].iter().map(|l| l.text.clone()).collect();
            if let v @ Some(_) = hooks.words(words) {
                return v;
            }
        }
        k = e + 1;
    }
    None
}

/// Calls that delete, move or write a literal path.
fn file_calls(source: &str, lits: &[Lit], hooks: &dyn Hooks) -> Verdict {
    let code = source.as_bytes();
    let mut i = 0;
    while i < code.len() {
        if !is_ident(code[i]) {
            i += 1;
            continue;
        }
        let at = i;
        while i < code.len() && is_ident(code[i]) {
            i += 1;
        }
        let name = &source[at..i];
        if (call_kind(name).is_none() && name != "replace")
            || lits.iter().any(|l| at > l.start && at < l.end)
        {
            continue;
        }
        let Some((kind, paths)) = call_paths(source, lits, at, i) else {
            continue;
        };
        for p in paths {
            let v = if kind == Kind::Delete {
                hooks.delete(p)
            } else {
                hooks.write(p)
            };
            if v.is_some() {
                return v;
            }
        }
    }
    None
}

/// What the call named at `at..end` does, and the literal paths it does it to.
fn call_paths<'a>(
    source: &str,
    lits: &'a [Lit],
    at: usize,
    end: usize,
) -> Option<(Kind, Vec<&'a str>)> {
    let code = source.as_bytes();
    let name = &source[at..end];
    let spaced = end + source[end..].len() - source[end..].trim_start().len();
    let paren = code.get(spaced) == Some(&b'(');
    let open = if paren {
        spaced
    } else {
        spaced.min(code.len())
    };
    let args = arguments(code, lits, open, paren);
    let mut kind = call_kind(name);
    let mut paths: Vec<&str> = args.iter().map(|l| l.text.as_str()).collect();
    let method = at > 0 && code[at - 1] == b'.';
    // `stream.write(text)` and `p.write_text(text)` take content, not a path (`Bun.write(path, data)` takes one).
    if method
        && (name == "write_text"
            || name == "write_bytes"
            || (name == "write" && !code[..at].ends_with(b"Bun.")))
    {
        kind = None;
    }
    if method && let Some(k) = path_method(name) {
        // `Path("/x").write_text(…)`: the path is in the constructor call earlier on the same line.
        let line = source[..at].rfind('\n').map_or(0, |n| n + 1);
        if let Some(from) = source[line..at].rfind("Path(") {
            kind = Some(k);
            paths = arguments(code, lits, line + from + 4, true)
                .iter()
                .map(|l| l.text.as_str())
                .collect();
        }
    }
    let kind = kind?;
    if kind == Kind::Open && !args.iter().any(|l| write_mode(&l.text)) {
        return None;
    }
    paths.retain(|s| matches(&PATHLIKE, s) && !matches(&URL, s));
    match kind {
        Kind::Copy => {
            paths.drain(..paths.len().saturating_sub(1));
        }
        Kind::Delete => {}
        _ => paths.truncate(1),
    }
    Some((kind, paths))
}

pub(super) fn is_script(w: &str) -> bool {
    matches!(w, "node" | "nodejs" | "bun" | "deno" | "perl" | "ruby")
        || w.strip_prefix("python")
            .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

pub(super) fn lang_of(cmd: &str) -> Lang {
    match cmd {
        c if c.starts_with("python") => Lang::Py,
        "perl" => Lang::Perl,
        "ruby" => Lang::Ruby,
        _ => Lang::Js,
    }
}

/// The option that puts the program on the command line.
pub(super) fn inline_flag(lang: &Lang, a: &str) -> bool {
    let cluster = |ends: &[char]| {
        a.len() > 1
            && a.starts_with('-')
            && a[1..].chars().all(|c| c.is_ascii_alphabetic())
            && a.ends_with(ends)
    };
    match lang {
        Lang::Py => cluster(&['c']),
        Lang::Js => matches!(a, "-e" | "-p" | "--eval" | "--print"),
        Lang::Perl | Lang::Ruby => cluster(&['e', 'E']),
    }
}

/// `python -c`, `node -e`, `perl -e`, `ruby -e`, `deno eval`: the code string and its language.
pub(super) fn inline_code(cmd: &str, args: &[String]) -> Option<(String, Lang)> {
    if !is_script(cmd) {
        return None;
    }
    let lang = lang_of(cmd);
    if cmd == "deno" {
        if args.first().is_none_or(|a| a != "eval") || args.len() < 2 {
            return None;
        }
        let code: Vec<&str> = args[1..]
            .iter()
            .map(String::as_str)
            .filter(|a| !a.starts_with('-'))
            .collect();
        return Some((code.join("\n"), lang));
    }
    let code: Vec<&str> = args
        .windows(2)
        .filter(|w| inline_flag(&lang, &w[0]))
        .map(|w| w[1].as_str())
        .collect();
    (!code.is_empty()).then(|| (code.join("\n"), lang))
}
