//! The files a call changes and how many lines, read from the call's own input: the `files` of a `tool_ended` event.
//! Paths and counts only; a count the input does not show is absent, never guessed.
//!
//! | tool                                   | input                                                    |
//! |----------------------------------------|----------------------------------------------------------|
//! | claude `Edit`, `MultiEdit`, `Write`    | `file_path` with `old_string`/`new_string`, `edits` or `content` |
//! | opencode `edit`, `write`               | `filePath` with `oldString`/`newString` or `content`     |
//! | codex `apply_patch` (`file_change`)    | `changes: [{path, kind}]`: no counts                     |
//! | omp `edit`, `write`                    | a hashline patch in `input`, or `path` with `content`    |
//! | a patch of `*** Update File:` sections | `patchText`, `patch` or `input`                          |

use std::path::Path;

use serde_json::Value;

use crate::engine_events::{FileDelta, FileOp, is_file};

/// The most files one call reports.
const MAX_FILES: usize = 50;

pub(crate) fn of(tool: &str, input: &Value, work: &Path) -> Vec<FileDelta> {
    let mut files = match tool {
        "Edit" | "MultiEdit" | "edit" | "Write" | "write" | "NotebookEdit" => edit(input),
        "apply_patch" | "patch" => input["changes"].as_array().map_or_else(
            || patch_of(input),
            |changes| changes.iter().filter_map(change).collect(),
        ),
        _ => vec![],
    };
    files.retain(|f| is_file(&f.path));
    files.truncate(MAX_FILES);
    for f in &mut files {
        if let Ok(relative) = Path::new(&f.path).strip_prefix(work) {
            f.path = relative.to_string_lossy().into_owned();
        }
    }
    files
}

fn delta(path: &str, op: FileOp, added: Option<u32>, removed: Option<u32>) -> FileDelta {
    FileDelta {
        path: path.to_string(),
        op,
        added,
        removed,
    }
}

/// codex's `file_change`: `{path, kind: add | delete | update}`.
fn change(c: &Value) -> Option<FileDelta> {
    let op = match c["kind"].as_str() {
        Some("add") => FileOp::Added,
        Some("delete") => FileOp::Deleted,
        _ => FileOp::Edited,
    };
    Some(delta(c["path"].as_str()?, op, None, None))
}

fn text<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v[*k].as_str())
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Lines added and removed by replacing `old` with `new`: what the two share at the start and at the end is not counted.
fn replaced(old: &str, new: &str) -> (u32, u32) {
    let (old, new): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (
        count(new.len() - head - tail),
        count(old.len() - head - tail),
    )
}

fn edit(input: &Value) -> Vec<FileDelta> {
    let Some(path) = text(input, &["file_path", "filePath", "path", "notebook_path"]) else {
        // omp's `edit`: the patch names its files itself.
        return patch_of(input);
    };
    if let Some(content) = input["content"].as_str() {
        let added = count(content.lines().count());
        return vec![delta(path, FileOp::Edited, Some(added), None)];
    }
    let edits = input["edits"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(input), Vec::as_slice);
    let mut total: Option<(u32, u32)> = None;
    for e in edits {
        let old = text(e, &["old_string", "oldString", "old_text", "oldText"]);
        let new = text(e, &["new_string", "newString", "new_text", "newText"]);
        if let (Some(old), Some(new)) = (old, new) {
            let (a, r) = replaced(old, new);
            let t = total.get_or_insert((0, 0));
            *t = (t.0.saturating_add(a), t.1.saturating_add(r));
        }
    }
    vec![delta(
        path,
        FileOp::Edited,
        total.map(|t| t.0),
        total.map(|t| t.1),
    )]
}

fn patch_of(input: &Value) -> Vec<FileDelta> {
    match text(input, &["patchText", "patch", "input"]) {
        Some(p) if p.contains("*** ") => sections(p),
        Some(p) => hashline(p),
        None => vec![],
    }
}

/// `*** Add File: a`, `*** Update File: a` (with `*** Move to: b`), `*** Delete File: a`, then `+` and `-` lines.
fn sections(patch: &str) -> Vec<FileDelta> {
    let mut out: Vec<FileDelta> = vec![];
    for line in patch.lines() {
        let open = [
            ("*** Add File: ", FileOp::Added),
            ("*** Update File: ", FileOp::Edited),
            ("*** Delete File: ", FileOp::Deleted),
        ]
        .iter()
        .find_map(|(head, op)| Some((line.strip_prefix(head)?, *op)));
        if let Some((path, op)) = open {
            let counts = (op != FileOp::Deleted).then_some(0);
            out.push(delta(path.trim(), op, counts, counts));
            continue;
        }
        let Some(f) = out.last_mut() else { continue };
        if let Some(to) = line.strip_prefix("*** Move to: ") {
            f.path = to.trim().to_string();
            f.op = FileOp::Renamed;
        } else if line.starts_with('+') {
            f.added = f.added.map(|n| n.saturating_add(1));
        } else if line.starts_with('-') {
            f.removed = f.removed.map(|n| n.saturating_add(1));
        }
    }
    out
}

/// omp's hashline patch: `[path#TAG]` sections; `SWAP a.=b:`, `DEL a.=b`, `INS.…:` and `+` body lines; `REM`, `MV to`.
/// A `.BLK` operation names a block whose size the patch does not say: that file's `removed` is absent.
fn hashline(patch: &str) -> Vec<FileDelta> {
    let mut out: Vec<FileDelta> = vec![];
    for line in patch.lines() {
        if let Some(head) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let path = head.rsplit_once('#').map_or(head, |(p, _)| p);
            out.push(delta(path, FileOp::Edited, Some(0), Some(0)));
            continue;
        }
        let Some(f) = out.last_mut() else { continue };
        if line.starts_with('+') {
            f.added = f.added.map(|n| n.saturating_add(1));
        } else if line == "REM" {
            (f.op, f.added, f.removed) = (FileOp::Deleted, None, None);
        } else if let Some(to) = line.strip_prefix("MV ") {
            f.path = to.trim().trim_matches('"').to_string();
            f.op = FileOp::Renamed;
        } else if line.starts_with("SWAP.BLK") || line.starts_with("DEL.BLK") {
            f.removed = None;
        } else if let Some(range) = line
            .strip_prefix("SWAP ")
            .or_else(|| line.strip_prefix("DEL "))
        {
            let range = range.trim_end_matches(':');
            let (from, to) = range.split_once(".=").unwrap_or((range, range));
            if let (Ok(a), Ok(b)) = (from.trim().parse::<u32>(), to.trim().parse::<u32>()) {
                f.removed = f.removed.map(|n| n.saturating_add(b.saturating_sub(a) + 1));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn run(tool: &str, input: Value) -> Vec<(String, FileOp, Option<u32>, Option<u32>)> {
        of(tool, &input, Path::new("/w"))
            .into_iter()
            .map(|f| (f.path, f.op, f.added, f.removed))
            .collect()
    }

    // omp writes to another agent with the tool it writes files with.
    #[test]
    fn a_note_to_another_agent_is_not_a_changed_file() {
        let of = |path: &str| {
            let input = serde_json::json!({"path": path, "content": "a"});
            super::of("write", &input, std::path::Path::new("/work")).len()
        };
        assert_eq!((of("agent://Folders"), of("/work/a")), (0, 1));
    }

    #[test]
    fn each_engines_edit_says_its_files_and_the_lines_that_changed() {
        let one = |p: &str, op, a, r| vec![(p.to_string(), op, a, r)];
        assert_eq!(
            run(
                "Edit",
                json!({"file_path": "/w/src/a.rs", "old_string": "a\nb\nc", "new_string": "a\nB\nB2\nc"})
            ),
            one("src/a.rs", FileOp::Edited, Some(2), Some(1))
        );
        assert_eq!(
            run(
                "MultiEdit",
                json!({"file_path": "a", "edits": [
                {"old_string": "x", "new_string": "y"}, {"old_string": "p\nq", "new_string": "p"}]})
            ),
            one("a", FileOp::Edited, Some(1), Some(2))
        );
        assert_eq!(
            run("write", json!({"filePath": "/w/n", "content": "1\n2\n"})),
            one("n", FileOp::Edited, Some(2), None)
        );
        assert_eq!(
            run(
                "apply_patch",
                json!({"changes": [{"path": "/w/c.txt", "kind": "add"}]})
            ),
            one("c.txt", FileOp::Added, None, None)
        );
        assert_eq!(
            run(
                "edit",
                json!({"input": "[src/b.rs#1A2B]\nSWAP 3.=4:\n+x\nDEL 9\nINS.TAIL:\n+y\n"})
            ),
            one("src/b.rs", FileOp::Edited, Some(2), Some(3))
        );
        assert_eq!(
            run("edit", json!({"input": "[b#1A2B]\nSWAP.BLK 3:\n+x\n"})),
            one("b", FileOp::Edited, Some(1), None)
        );
        assert_eq!(
            run(
                "apply_patch",
                json!({"patchText": "*** Begin Patch\n*** Update File: a\n*** Move to: b\n-x\n+y\n+z\n*** Delete File: d\n*** End Patch"})
            ),
            vec![
                ("b".to_string(), FileOp::Renamed, Some(2), Some(1)),
                ("d".to_string(), FileOp::Deleted, None, None),
            ]
        );
        assert!(run("Bash", json!({"command": "rm x"})).is_empty());
    }
}
