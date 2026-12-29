//! Commands that act on many files at once: writers and removers, `rsync`, `find`, `sed -i`, and the tools run in bash.

use super::checkouts::delete_verdict;
use super::files::{
    State, first_delete, refers_to_loop, under_temp, unresolved, unresolved_verdict, write_verdict,
};
use super::inline::{inline_code, is_script};
use super::shell;
use super::walk::{cmd_name, code_verdict, shell_c, unwrap};
use super::{Ctx, Verdict};

/// Commands whose arguments are files they create, change or delete. `true`: only the destination.
pub(super) fn writer(cmd: &str) -> Option<bool> {
    match cmd {
        "rm" | "rmdir" | "unlink" | "touch" | "mkdir" | "tee" | "truncate" | "mv" => Some(false),
        "cp" | "install" | "ln" => Some(true),
        _ => None,
    }
}

/// Commands that remove or move what their path arguments name (lower case: PowerShell's aliases ignore case).
pub(super) const DELETERS: &[&str] = &[
    "rm",
    "rmdir",
    "unlink",
    "mv",
    "trash",
    "trash-put",
    "shred",
    "remove-item",
    "ri",
    "del",
    "erase",
    "rd",
    "move-item",
];
/// Removers that take whole trees.
pub(super) const REMOVERS: &[&str] = &[
    "rm",
    "trash",
    "trash-put",
    "shred",
    "remove-item",
    "ri",
    "del",
    "erase",
    "rd",
];
/// `chmod -R 000 <dir>` leaves a checkout unusable; it is treated as a delete.
pub(super) const PERMISSION: &[&str] = &["chmod", "chown", "chgrp"];
/// What `find -exec` can run on the files it finds that changes them (a write, short of a delete).
pub(super) const EXEC_WRITERS: &[&str] = &[
    "sed", "perl", "install", "cp", "ln", "touch", "tee", "dd", "rsync",
];
pub(super) const SHELLS: &[&str] = &["bash", "sh", "zsh", "dash"];

fn writer_paths<'a>(cmd: &str, args: &'a [String]) -> Vec<&'a str> {
    let last = writer(cmd) == Some(true);
    let mut paths = Vec::new();
    let mut target = None;
    let mut after_dashes = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        if after_dashes {
            paths.push(a);
        } else if a == "--" {
            after_dashes = true;
        } else if (a == "-t" || a == "--target-directory") && last {
            target = Some(it.next().map_or("", String::as_str));
        } else if let Some(t) = a.strip_prefix("--target-directory=") {
            target = Some(t);
        } else if a.starts_with('-') {
            if ["-m", "-s", "-t", "-d", "-r", "-o", "-g"].contains(&a)
                && !["cp", "mv", "rm"].contains(&cmd)
            {
                it.next();
            }
        } else {
            paths.push(a);
        }
    }
    if let Some(t) = target {
        return vec![t];
    }
    paths.retain(|p| !p.is_empty());
    if last {
        paths.split_off(paths.len().saturating_sub(1))
    } else {
        paths
    }
}

/// Long `rsync` options whose value is the next word, so it is not mistaken for a path.
const RSYNC_VALUE_FLAGS: &str = "rsh exclude include filter exclude-from include-from files-from rsync-path log-file backup-dir suffix chmod chown timeout link-dest compare-dest copy-dest temp-dir partial-dir max-size min-size max-delete bwlimit port password-file out-format";

/// `rsync`: the destination is written; `--delete*` removes what is there, `--remove-source-files` what it copied from.
pub(super) fn rsync(ctx: &Ctx, args: &[String], state: &State) -> Verdict {
    let mut paths = Vec::new();
    let (mut delete, mut moves, mut dry) = (false, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        // `-n` anywhere in a short cluster, unless an option that takes the rest as its value comes first.
        let short_dry = a.strip_prefix('-').is_some_and(|f| {
            !f.starts_with('-')
                && f.find('n')
                    .is_some_and(|n| !f[..n].contains(['e', 'f', 'B', 'T', 'M', '-']))
        });
        dry |= a == "--dry-run" || short_dry;
        let value_cluster = a.len() > 1
            && a.starts_with('-')
            && a[1..].chars().all(|c| c.is_ascii_alphabetic())
            && a.ends_with(['e', 'f', 'B', 'T', 'M']);
        let long = a.strip_prefix("--");
        if long.is_some_and(|l| l == "del" || l == "delete" || l.starts_with("delete-")) {
            delete = true;
        } else if a == "--remove-source-files" {
            moves = true;
        } else if long.is_some_and(|l| RSYNC_VALUE_FLAGS.split(' ').any(|f| f == l))
            || value_cluster
        {
            it.next();
        } else if !a.is_empty() && !a.starts_with('-') {
            paths.push(a);
        }
    }
    let [sources @ .., dest] = paths.as_slice() else {
        return None;
    };
    if sources.is_empty() {
        return None; // one path only lists it
    }
    // `host:path` is remote, `C:\x` is not.
    let local = |p: &str| {
        !p.starts_with("rsync://")
            && p.find(['/', '\\', ':'])
                .is_none_or(|i| i < 2 || p.as_bytes()[i] != b':')
    };
    let removes = delete && !dry;
    if local(dest) {
        if removes
            && unresolved(state, dest)
            && !under_temp(ctx, dest)
            && let v @ Some(_) = unresolved_verdict(ctx, "rsync --delete", dest)
        {
            return v;
        }
        let v = write_verdict(ctx, dest, &state.cwd).or_else(|| {
            removes
                .then(|| delete_verdict(ctx, dest, &state.cwd, "rsync --delete into"))
                .flatten()
        });
        if v.is_some() {
            return v;
        }
    }
    if !moves || dry {
        return None;
    }
    first_delete(
        ctx,
        sources.iter().copied().filter(|p| local(p)),
        &state.cwd,
        "rsync --remove-source-files on",
    )
}

/// A recursive, glob or loop delete whose target cannot be told: it may be a checkout that is not yours.
fn bulk(ctx: &Ctx, cmd: &str, args: &[String], paths: &[&str], state: &State) -> Verdict {
    if !REMOVERS.contains(&cmd) {
        return None;
    }
    let recursive = args.iter().any(|a| {
        if cmd == "rm" {
            a == "--recursive"
                || a.strip_prefix('-').is_some_and(|f| {
                    f.chars()
                        .take_while(char::is_ascii_alphabetic)
                        .any(|c| c == 'r' || c == 'R')
                })
        } else {
            let a = a.to_ascii_lowercase();
            a == "/s"
                || a.strip_prefix("-r")
                    .is_some_and(|r| r.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        }
    });
    let lost = paths.iter().find(|p| {
        unresolved(state, p)
            && !under_temp(ctx, p)
            && (recursive || p.contains(['*', '?', '[']) || refers_to_loop(state, p))
    })?;
    let target = match &state.lost {
        Some(cd) if !lost.contains(['$', '`']) => cd.as_str(),
        _ => lost,
    };
    let flag = if recursive { " -r" } else { "" };
    unresolved_verdict(ctx, &format!("{cmd}{flag}"), target)
}

/// The arguments of omp's `lsp` and `ast_edit` run as commands, or `None` when they cannot all be read.
fn tool_input(
    args: &[String],
    stdin: Option<&str>,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    use serde_json::{Map, Value};
    let mut input = Map::new();
    let mut paths = Vec::new();
    let merge = |input: &mut Map<String, Value>, json: Option<&str>| {
        let parsed: Map<String, Value> = serde_json::from_str(json?).ok()?;
        input.extend(parsed);
        Some(())
    };
    let mut i = 0;
    while i < args.len() {
        let (flag, joined) = match args[i].split_once('=') {
            Some((f, v))
                if f.len() > 2
                    && f.starts_with("--")
                    && f[2..]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
            {
                (f, Some(v))
            }
            _ => (args[i].as_str(), None),
        };
        let mut next = || {
            joined.or_else(|| {
                i += 1;
                args.get(i).map(String::as_str)
            })
        };
        if flag == "-j" || flag == "--json" {
            let v = next();
            merge(&mut input, if v == Some("-") { stdin } else { v })?;
        } else if flag == "-" || flag.starts_with('@') {
            merge(&mut input, if flag == "-" { stdin } else { None })?;
        } else if flag == "--paths" {
            if let Some(v) = joined {
                paths.push(Value::from(v));
            } else {
                while let Some(p) = args.get(i + 1).filter(|p| !p.starts_with(['-', '@'])) {
                    paths.push(Value::from(p.as_str()));
                    i += 1;
                }
            }
            if args.get(i + 1).is_some_and(|p| p.starts_with('@')) {
                return None;
            }
        } else if flag == "--apply" || flag == "--no-apply" {
            input.insert(
                "apply".into(),
                Value::from(flag == "--apply" && joined != Some("false")),
            );
        } else if let Some(name) = flag.strip_prefix("--") {
            if let Some(v) = next() {
                input.insert(name.replace('-', "_"), Value::from(v));
            }
        } else if !flag.starts_with('-') {
            input.entry("action").or_insert_with(|| Value::from(flag));
        }
        i += 1;
    }
    if !paths.is_empty() {
        input.insert("paths".into(), Value::from(paths));
    }
    Some(input)
}

/// `lsp` and `ast_edit` inside `bash` are decided like the tools: what they would change is written.
pub(super) fn tool(
    ctx: &Ctx,
    name: &str,
    args: &[String],
    stdin: Option<&str>,
    state: &State,
) -> Verdict {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return None;
    }
    let paths = tool_input(args, stdin).map(|input| {
        if name == "lsp" {
            super::payload::lsp_writes(&input)
        } else {
            super::payload::ast_edit_writes(&input)
        }
    });
    let Some(paths) = paths else {
        return unresolved_verdict(ctx, name, &args.join(" "));
    };
    if let Some(lost) = paths.iter().find(|p| unresolved(state, p)) {
        return unresolved_verdict(ctx, name, lost);
    }
    paths.iter().find_map(|p| write_verdict(ctx, p, &state.cwd))
}

/// The files `sed -i` / `perl -i` edit: the positional arguments after the script.
fn in_place_files<'a>(cmd: &str, args: &'a [String]) -> Vec<&'a str> {
    let mut files = Vec::new();
    let mut scripted = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        let cluster = a.len() > 1
            && a.starts_with('-')
            && a[1..].chars().all(|c| c.is_ascii_alphabetic())
            && (a.ends_with(['e', 'f']) || (cmd == "perl" && a.ends_with('E')));
        if cluster {
            scripted = true;
            it.next();
        } else if a.starts_with("--expression") || a.starts_with("--file") {
            scripted = true;
            if !a.contains('=') {
                it.next();
            }
        } else if !a.is_empty() && !a.starts_with('-') {
            files.push(a);
        }
    }
    if !scripted && !files.is_empty() {
        files.remove(0);
    }
    files
}

/// `find <roots> -delete` and `-exec rm|mv|chmod|sed -i … {}`: what it does to every file under the roots.
pub(super) fn find(ctx: &Ctx, args: &[String], state: &State) -> Verdict {
    let mut i = 0;
    while args.get(i).is_some_and(|a| {
        matches!(a.as_str(), "-H" | "-L" | "-P")
            || a.starts_with("-D")
            || a.strip_prefix("-O")
                .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
    }) {
        i += 1;
    }
    let mut roots = Vec::new();
    while let Some(a) = args.get(i).filter(|a| !a.starts_with(['-', '(', '!', ')'])) {
        roots.push(a.as_str());
        i += 1;
    }
    if roots.is_empty() {
        roots.push(".");
    }
    let mut execs: Vec<&[String]> = Vec::new();
    let mut delete = false;
    while i < args.len() {
        if args[i] == "-delete" {
            delete = true;
        } else if matches!(args[i].as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
            let end = args[i + 1..]
                .iter()
                .position(|a| a == ";" || a == "+")
                .map_or(args.len(), |k| i + 1 + k);
            execs.push(&args[i + 1..end]);
            i = end;
        }
        i += 1;
    }
    let lost = roots
        .iter()
        .find(|r| unresolved(state, r) && !under_temp(ctx, r));
    let gone = |what: &str| match lost {
        None => first_delete(ctx, roots.iter().copied(), &state.cwd, what),
        Some(lost) => unresolved_verdict(
            ctx,
            what.strip_suffix(" under").unwrap_or(what),
            state.lost.as_deref().unwrap_or(lost),
        ),
    };
    if delete && let v @ Some(_) = gone("find -delete under") {
        return v;
    }
    for exec in execs {
        let Some(first) = exec.first() else { continue };
        let c = cmd_name(first).to_ascii_lowercase();
        let c = c.as_str();
        let v = if DELETERS.contains(&c) || PERMISSION.contains(&c) {
            gone(&format!("find -exec {c} under"))
        } else if SHELLS.contains(&c) {
            let flag = exec.iter().position(|a| shell_c(a));
            let script = exec.get(flag.map_or(0, |f| f + 1));
            let risky = script.is_some_and(|s| {
                shell::parse(s).iter().any(|s| {
                    unwrap(&s.words).0.first().is_some_and(|w| {
                        let n = cmd_name(w).to_ascii_lowercase();
                        DELETERS.contains(&n.as_str()) || PERMISSION.contains(&n.as_str())
                    })
                })
            });
            risky
                .then(|| gone(&format!("find -exec {c} -c … under")))
                .flatten()
        } else if EXEC_WRITERS.contains(&c) {
            roots.iter().find_map(|r| write_verdict(ctx, r, &state.cwd))
        } else {
            None
        };
        if v.is_some() {
            return v;
        }
    }
    None
}

/// Commands judged by the files they name.
pub(super) fn file_verdict(ctx: &Ctx, cmd: &str, args: &[String], state: &State) -> Verdict {
    let lower = cmd.to_ascii_lowercase();
    let lc = lower.as_str();
    if PERMISSION.contains(&lc) {
        permission_verdict(ctx, cmd, args, state)
    } else if cmd == "sed" || cmd == "perl" {
        edit_verdict(ctx, cmd, args, state)
    } else if is_script(cmd) {
        let (code, lang) = inline_code(cmd, args)?;
        code_verdict(ctx, &code, &lang, state)
    } else if writer(cmd).is_some() || DELETERS.contains(&lc) {
        remove_verdict(ctx, cmd, lc, args, state)
    } else {
        None
    }
}

/// A recursive `chmod` / `chown`.
fn permission_verdict(ctx: &Ctx, cmd: &str, args: &[String], state: &State) -> Verdict {
    let recursive = args.iter().any(|a| {
        a == "--recursive"
            || a.strip_prefix('-').is_some_and(|f| {
                f.chars()
                    .take_while(char::is_ascii_alphabetic)
                    .any(|c| c == 'r' || c == 'R')
            })
    });
    if !recursive {
        return None;
    }
    let paths = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with('-'))
        .skip(1);
    first_delete(ctx, paths, &state.cwd, &format!("{cmd} -R on"))
}

/// `sed` and `perl`: the program they run, or the files they edit in place.
fn edit_verdict(ctx: &Ctx, cmd: &str, args: &[String], state: &State) -> Verdict {
    let in_place = args.iter().any(|a| {
        (cmd == "sed" && a.starts_with("--in-place"))
            || a.strip_prefix('-').is_some_and(|f| {
                f.chars()
                    .take_while(char::is_ascii_alphabetic)
                    .any(|c| c == 'i')
            })
    });
    inline_code(cmd, args)
        .and_then(|(code, lang)| code_verdict(ctx, &code, &lang, state))
        .or_else(|| {
            if !in_place {
                return None;
            }
            in_place_files(cmd, args)
                .into_iter()
                .find_map(|p| write_verdict(ctx, p, &state.cwd))
        })
}

/// Writers and removers.
fn remove_verdict(ctx: &Ctx, cmd: &str, lc: &str, args: &[String], state: &State) -> Verdict {
    let paths = writer_paths(cmd, args);
    bulk(ctx, lc, args, &paths, state)
        .or_else(|| {
            writer(cmd)?;
            paths.iter().find_map(|p| write_verdict(ctx, p, &state.cwd))
        })
        .or_else(|| {
            if !DELETERS.contains(&lc) {
                return None;
            }
            // `mv a b` removes `a`; with `-t` every path is a source.
            let moves = lc == "mv" || lc == "move-item";
            let keep = paths.len() - usize::from(moves && !paths.is_empty());
            let target = (moves && args.iter().any(|a| a == "-t"))
                .then(|| paths.last().copied())
                .flatten();
            let gone = paths[..keep].iter().copied().chain(target);
            first_delete(ctx, gone, &state.cwd, cmd)
        })
}
