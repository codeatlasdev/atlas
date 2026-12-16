//! `memory.md` stays bounded (#1066): its size is reported, and what passes the cap moves to `memory.archive.md`.
//!
//! The docs promise 64 KiB and `crewmate_memory_set` cuts there, but the agent appends to the file directly and the
//! prompt says "read it first": the files seen in a month of use were 334, 103, 93, 82 and 56 KB, 297 KB of the largest
//! an append-only log of rounds. So hostd keeps the bound itself:
//!
//! * **See it.** `crewmate_list` carries `memory: {bytes, cap, over, archive_bytes}`; `crewmate_memory` carries the same
//!   next to the text; a crewmate over [`CAP_BYTES`] says so in its settings.
//! * **Move the overflow, never lose it.** [`archive`] takes the oldest *sections* out of `memory.md` until it is down to
//!   [`TARGET_BYTES`] (so the next appends do not trigger it again) and appends them, verbatim, to the archive, which
//!   lives in hostd's directory, is named by no prompt and cannot be read by an isolated crewmate. The archive is
//!   written first and the memory second, and the memory is read again just before: a write that raced the move cancels
//!   it. Every move is audited (`memory_archived`) next to the `memory_changed` line the new digest needs.
//! * **When.** On demand (`crewmate_memory_archive`, the owner's button), and automatically when a task of a crewmate
//!   whose memory is past the cap is about to start ([`tidy`]), so the prompt's "read it first" is a file under the cap.
//!   Neither runs while another task of the crewmate is running: its agent may be appending.
//!
//! **Sections.** What counts as one is read from the text, so any file an agent wrote splits somewhere sensible:
//!
//! 1. Markdown headings (`#` to `######`, up to three spaces of indent, never inside a fenced code block). The unit level
//!    is the shallowest level that heads at least two sections (a title used once above `##` sections is not a
//!    section), and a heading of any shallower level also starts a unit. The text before the first unit start (the
//!    file's title and standing notes) is never moved.
//! 2. A file with no heading splits at blank lines (paragraphs).
//! 3. When the newest section alone is still over the target (one heading over a 300 KB log), it is cut the same way
//!    at finer grain: deeper headings, then paragraphs, then lines. Its heading line stays, the newest part stays, the
//!    middle moves.
//!
//! The newest section (the last: memory is appended) always stays, so a move never empties the file. Every cut is on a
//! line boundary, so what moves and what stays are both whole lines, and together they are the old text exactly.

use serde_json::{Value, json};

use super::actor::Actor;
use super::store::{Crewmate, Task, TaskState};
use crate::server::Hub;

/// The most `memory.md` should hold: what the docs promise and `crewmate_memory_set` cuts at.
pub const CAP_BYTES: usize = 64 * 1024;
/// What a move leaves in the file: under the cap with room, so the next appends do not trigger another move at once.
pub const TARGET_BYTES: usize = CAP_BYTES / 4 * 3;
/// The most of the archive `crewmate_memory` returns.
pub const ARCHIVE_READ_MAX: u64 = 1 << 20;

/// The `memory` object of a listed crewmate and of `crewmate_memory`: the size of the file and of its archive.
pub(crate) fn report(hub: &Hub, id: &str) -> Value {
    let store = &hub.crew.store;
    let bytes = store.memory_len(id);
    json!({
        "bytes": bytes,
        "cap": CAP_BYTES,
        "over": bytes > CAP_BYTES as u64,
        "archive_bytes": store.memory_archive_len(id),
    })
}

// ── sections ────────────────────────────────────────────────────────────────

/// The text of `memory.md` split in two: what stays and what moves, in their file order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Split {
    pub kept: String,
    pub moved: String,
    /// How many sections (or pieces of the newest one) moved.
    pub sections: usize,
}

/// The ATX heading level of `line` (1 to 6), when it is one.
fn heading_level(line: &str) -> Option<usize> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line[indent..].trim_end_matches(['\n', '\r']);
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    ((1..=6).contains(&hashes) && (rest.len() == hashes || rest[hashes..].starts_with([' ', '\t'])))
        .then_some(hashes)
}

/// The heading level of each line, `None` for a line that is not a heading or is inside a fenced code block.
fn levels(lines: &[&str]) -> Vec<Option<usize>> {
    let mut fence: Option<(char, usize)> = None;
    lines
        .iter()
        .map(|l| {
            let t = l.trim_start();
            let run = |c: char| t.chars().take_while(|x| *x == c).count();
            let opens = [('`', run('`')), ('~', run('~'))]
                .into_iter()
                .find(|(_, n)| *n >= 3);
            match (fence, opens) {
                (Some((c, n)), Some((o, m))) if c == o && m >= n && t.trim_end() == &t[..m] => {
                    fence = None;
                    None
                }
                (Some(_), _) => None,
                (None, Some(f)) => {
                    fence = Some(f);
                    None
                }
                (None, None) => heading_level(l),
            }
        })
        .collect()
}

fn len_of(lines: &[&str]) -> usize {
    lines.iter().map(|l| l.len()).sum()
}

/// Where the sections of `lines` start (indices, ascending), and where the standing preamble ends (the first start).
fn section_starts(lines: &[&str], levels: &[Option<usize>]) -> Vec<usize> {
    let mut counts = [0usize; 7];
    for l in levels.iter().flatten() {
        counts[*l] += 1;
    }
    // The shallowest level that heads two sections or more; else the shallowest there is.
    let unit = (1..=6)
        .find(|l| counts[*l] >= 2)
        .or_else(|| (1..=6).find(|l| counts[*l] >= 1));
    if let Some(unit) = unit {
        // A shallower heading above the first section of the unit level is the file's title, part of what stays.
        let first_unit = levels.iter().position(|l| *l == Some(unit));
        return levels
            .iter()
            .enumerate()
            .filter(|(i, l)| first_unit.is_some_and(|f| *i >= f) && l.is_some_and(|l| l <= unit))
            .map(|(i, _)| i)
            .collect();
    }
    paragraph_starts(lines)
}

/// The first line of each paragraph: a non-blank line after a blank one (or the first line).
fn paragraph_starts(lines: &[&str]) -> Vec<usize> {
    let mut starts = vec![];
    let mut blank_before = true;
    for (i, l) in lines.iter().enumerate() {
        let blank = l.trim().is_empty();
        if !blank && blank_before {
            starts.push(i);
        }
        blank_before = blank;
    }
    starts
}

/// How finely the newest section is cut when it alone is over the target.
#[derive(Clone, Copy)]
enum Grain {
    Headings,
    Paragraphs,
    Lines,
}

/// The first index `k` of `lines` (at least 1: something moves) such that `lines[k..]` fits in `room` bytes and starts a
/// block of the grain; the last line at worst (a single line longer than the room stays whole).
fn tail_start(lines: &[&str], room: usize) -> usize {
    let lv = levels(lines);
    for grain in [Grain::Headings, Grain::Paragraphs, Grain::Lines] {
        let starts: Vec<usize> = match grain {
            Grain::Headings => lv
                .iter()
                .enumerate()
                .filter(|(i, l)| *i >= 1 && l.is_some())
                .map(|(i, _)| i)
                .collect(),
            Grain::Paragraphs => paragraph_starts(lines)
                .into_iter()
                .filter(|i| *i >= 1)
                .collect(),
            Grain::Lines => (1..lines.len()).collect(),
        };
        if let Some(k) = starts.into_iter().find(|k| len_of(&lines[*k..]) <= room) {
            return k;
        }
    }
    lines.len() - 1
}

/// Split `text` so what stays is at most `target` bytes when the text has a way to be cut that far, oldest first.
/// `None` when the text is already within `target`, or has nothing that can move.
pub(crate) fn overflow(text: &str, target: usize) -> Option<Split> {
    if text.len() <= target {
        return None;
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let lv = levels(&lines);
    let starts = section_starts(&lines, &lv);
    let &first = starts.first()?;
    // Whole sections, oldest first, while more than one is left and the text is over the target.
    let mut kept_from = 0; // index into `starts` of the oldest section that stays
    let mut size = text.len();
    while size > target && kept_from + 1 < starts.len() {
        let end = starts[kept_from + 1];
        size -= len_of(&lines[starts[kept_from]..end]);
        kept_from += 1;
    }
    let (kept, moved, sections) = if size <= target {
        let from = starts[kept_from];
        (
            [&lines[..first], &lines[from..]].concat(),
            lines[first..from].to_vec(),
            kept_from,
        )
    } else {
        // One section left and still too big: keep its heading and its newest part, move the middle.
        let from = starts[kept_from];
        let head_is_heading = lv[from].is_some();
        let body_from = if head_is_heading { from + 1 } else { from };
        let fixed = len_of(&lines[..first]) + len_of(&lines[from..body_from]);
        let room = target.saturating_sub(fixed);
        let section = &lines[body_from..];
        // `tail_start` counts from the start of its slice: the body.
        let k = body_from + tail_start(section, room);
        let moved: Vec<&str> = [&lines[first..from], &lines[body_from..k]].concat();
        let kept: Vec<&str> = [&lines[..first], &lines[from..body_from], &lines[k..]].concat();
        (kept, moved, kept_from + 1)
    };
    if moved.is_empty() {
        return None;
    }
    Some(Split {
        kept: kept.concat(),
        moved: moved.concat(),
        sections,
    })
}

// ── moving ──────────────────────────────────────────────────────────────────

/// Test only: runs between the write of the archive and the check that the memory is still what was read, where an agent's
/// append can land.
#[cfg(all(test, unix))]
pub(crate) static TEST_AFTER_ARCHIVE: crate::crew::test_scope::PerRuntime<
    std::sync::Arc<dyn Fn() + Send + Sync>,
> = crate::crew::test_scope::PerRuntime::new();

/// Who asked for a move.
pub(crate) enum By<'a> {
    /// The owner, through the command; `origin` is the connection's (`Hub::origin_of`).
    Owner(&'a str),
    /// hostd, before a task starts on a memory past the cap.
    Auto { task_id: &'a str },
}

/// What a move did.
#[derive(Debug)]
pub(crate) struct Moved {
    pub moved_bytes: usize,
    pub moved_sections: usize,
    pub kept_bytes: usize,
    pub archive_bytes: u64,
}

impl Moved {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "moved_bytes": self.moved_bytes, "moved_sections": self.moved_sections,
            "kept_bytes": self.kept_bytes, "archive_bytes": self.archive_bytes,
        })
    }
}

/// Why nothing moved.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A task of the crewmate is running: its agent may be appending, and a rewrite would lose that line.
    Busy,
    /// The file is already within [`TARGET_BYTES`] (or nothing in it can move).
    Nothing,
    /// The file could not be read or written; the text is what the file system said.
    Io(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Busy => f.write_str(
                "a task of this crewmate is running and may be writing its memory; archive when it is idle",
            ),
            Refused::Nothing => f.write_str("memory.md is already small enough: nothing to move"),
            Refused::Io(e) => write!(f, "{e}"),
        }
    }
}

/// Whether a task other than `except` is running for `crewmate_id` (its agent may be appending to `memory.md`).
fn busy(hub: &Hub, crewmate_id: &str, except: Option<&str>) -> bool {
    let mut busy = false;
    hub.crew.store.scan_tasks(crewmate_id, |t: &Task| {
        busy |= t.state == TaskState::Running && Some(t.id.as_str()) != except;
    });
    busy
}

/// Move the oldest sections of `crewmate_id`'s memory to its archive until the file is within [`TARGET_BYTES`].
pub(crate) fn archive(hub: &Hub, crewmate_id: &str, by: &By<'_>) -> Result<Moved, Refused> {
    let store = &hub.crew.store;
    let except = match by {
        By::Auto { task_id } => Some(*task_id),
        By::Owner(_) => None,
    };
    if busy(hub, crewmate_id, except) {
        return Err(Refused::Busy);
    }
    let io = |e: std::io::Error| Refused::Io(e.to_string());
    let text = store.read_memory_whole(crewmate_id).map_err(io)?;
    let split = overflow(&text, TARGET_BYTES).ok_or(Refused::Nothing)?;
    let note = format!(
        "\n<!-- archived {} from memory.md: {} sections, {} bytes -->\n",
        jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ"),
        split.sections,
        split.moved.len()
    );
    let mut entry = format!("{note}{}", split.moved);
    if !entry.ends_with('\n') {
        entry.push('\n');
    }
    // The archive first: a crash after this loses nothing (the text is in both files).
    let archive_before = store
        .append_memory_archive(crewmate_id, &entry)
        .map_err(io)?;
    #[cfg(all(test, unix))]
    if let Some(hook) = TEST_AFTER_ARCHIVE.get() {
        hook();
    }
    // The agent may have appended since the read: then this move is stale, and cancelled.
    if store.read_memory_whole(crewmate_id).ok().as_deref() != Some(text.as_str()) {
        store.truncate_memory_archive(crewmate_id, archive_before);
        return Err(Refused::Busy);
    }
    if let Err(e) = store.write_memory_raw(crewmate_id, &split.kept) {
        store.truncate_memory_archive(crewmate_id, archive_before);
        return Err(io(e));
    }
    let moved = Moved {
        moved_bytes: split.moved.len(),
        moved_sections: split.sections,
        kept_bytes: split.kept.len(),
        archive_bytes: store.memory_archive_len(crewmate_id),
    };
    let actor = match by {
        By::Owner(origin) => Actor::from_origin(origin),
        By::Auto { .. } => Actor::system("memory_archive", None),
    };
    let mut fields = moved.to_json();
    fields["trigger"] = json!(match by {
        By::Owner(_) => "owner",
        By::Auto { .. } => "auto",
    });
    if let By::Auto { task_id } = by {
        fields["task_id"] = json!(task_id);
    }
    fields["actor"] = actor.to_value();
    fields["bytes_before"] = json!(text.len());
    hub.crew
        .audit
        .record(Some(crewmate_id), "memory_archived", fields);
    // The file changed by hostd's hand: the digest a task's end is compared with is this one.
    hub.crew
        .audit
        .memory_changed(crewmate_id, None, &split.kept, &actor);
    Ok(moved)
}

/// Before `task` starts: a memory past the cap is moved down, so the file the prompt says to read is within it. Said in the
/// audit; a move that cannot happen now (another task is running) leaves the warning on the crewmate and tries at the
/// next start.
pub(super) fn tidy(hub: &Hub, crewmate: &Crewmate, task: &Task) {
    if hub.crew.store.memory_len(&crewmate.id) <= CAP_BYTES as u64 {
        return;
    }
    match archive(hub, &crewmate.id, &By::Auto { task_id: &task.id }) {
        Ok(_) | Err(Refused::Nothing) => {}
        Err(e) => hub.crew.audit.record(
            Some(&crewmate.id),
            "memory_archive_skipped",
            json!({"task_id": task.id, "reason": e.to_string(), "bytes": hub.crew.store.memory_len(&crewmate.id)}),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` sections `## round i`, each of about `body` bytes: the append-only log an agent writes.
    fn rounds(n: usize, body: usize) -> String {
        (0..n)
            .map(|i| format!("## round {i}\n{}\n", "x".repeat(body)))
            .collect()
    }

    /// What every split must keep true: nothing lost, nothing added, both parts whole lines, the same text in the same order
    /// within each part, and the newest line kept.
    fn assert_lossless(text: &str, s: &Split) {
        let mut a: Vec<&str> = s.kept.split_inclusive('\n').collect();
        a.extend(s.moved.split_inclusive('\n'));
        a.sort_unstable();
        let mut b: Vec<&str> = text.split_inclusive('\n').collect();
        b.sort_unstable();
        assert_eq!(a, b, "text was lost or invented");
        assert!(s.moved.ends_with('\n'), "a cut inside a line");
        assert!(
            s.kept
                .trim_end()
                .ends_with(text.trim_end().lines().last().unwrap()),
            "newest line moved"
        );
    }

    #[test]
    fn a_memory_within_the_target_has_nothing_to_move() {
        assert_eq!(overflow(&rounds(3, 100), 10_000), None);
        assert_eq!(overflow("", 10), None);
    }

    // The oldest sections go, the newest stay, and no more than needed moves: the file lands under the target.
    #[test]
    fn the_oldest_sections_move_until_the_file_fits() {
        let text = rounds(10, 1000);
        let s = overflow(&text, 5000).unwrap();
        assert_lossless(&text, &s);
        assert!(s.kept.len() <= 5000, "{}", s.kept.len());
        assert!(s.kept.starts_with("## round 6\n"), "newest sections stay");
        assert!(
            s.moved.starts_with("## round 0\n")
                && s.moved.ends_with(&format!("{}\n", "x".repeat(1000)))
        );
        assert_eq!(s.sections, 6);
        // One section less than needed would not have fit: no more moved than necessary.
        assert!(s.kept.len() + 1000 > 5000);
        // Moved text is the old text, whole and in order.
        assert_eq!(format!("{}{}", s.moved, s.kept), text);
    }

    // A title used once above the sections is the file's header, not the oldest section: it never moves.
    #[test]
    fn a_title_above_the_sections_stays_and_so_do_the_notes_before_the_first_one() {
        let text = format!(
            "# Memory of Ana\nAlways answer in Portuguese.\n\n{}",
            rounds(8, 1000)
        );
        let s = overflow(&text, 4500).unwrap();
        assert_lossless(&text, &s);
        assert!(
            s.kept
                .starts_with("# Memory of Ana\nAlways answer in Portuguese.\n\n## round ")
        );
        assert!(!s.moved.contains("Always answer"));
        assert!(s.kept.contains("## round 7\n"));
    }

    // `#` lines inside a fenced block are shell comments, not sections: a cut there would split a code block in two.
    #[test]
    fn a_hash_line_inside_a_code_fence_is_no_section() {
        let block = "## deploy notes\n```sh\n# build\n## not a heading\ncargo build\n```\n";
        let text = format!("{}{block}{}", rounds(4, 1500), rounds(0, 0));
        let s = overflow(&text, 3000).unwrap();
        assert_lossless(&text, &s);
        // The fenced block is whole on one side.
        for part in [&s.kept, &s.moved] {
            assert_eq!(
                part.matches("```").count() % 2,
                0,
                "a fence was cut: {part}"
            );
        }
    }

    // A file with no heading at all splits at blank lines.
    #[test]
    fn a_memory_without_headings_splits_at_blank_lines() {
        let text: String = (0..20)
            .map(|i| format!("note {i}: {}\n\n", "y".repeat(300)))
            .collect();
        let s = overflow(&text, 3000).unwrap();
        assert_lossless(&text, &s);
        assert!(s.kept.len() <= 3000);
        assert!(s.kept.starts_with("note "), "starts at a paragraph");
        assert!(s.kept.contains("note 19:"));
    }

    // The incident: one heading over a 300 KB append-only log. The newest section is cut at finer grain; its heading and its
    // newest lines stay.
    #[test]
    fn one_huge_section_is_cut_by_lines_keeping_its_heading_and_its_newest_part() {
        let log: String = (0..3000)
            .map(|i| format!("- round {i}: {}\n", "z".repeat(90)))
            .collect();
        let text = format!("## log\n{log}");
        let s = overflow(&text, 20_000).unwrap();
        assert_lossless(&text, &s);
        assert!(s.kept.starts_with("## log\n- round "), "{}", &s.kept[..40]);
        assert!(s.kept.len() <= 20_000);
        assert!(
            s.kept
                .ends_with(&format!("- round 2999: {}\n", "z".repeat(90)))
        );
        assert!(s.moved.starts_with("- round 0:"));
    }

    // A single line longer than the target stays whole: the file is still over, and says so, but nothing is cut inside
    // a line.
    #[test]
    fn a_line_longer_than_the_target_is_never_cut() {
        let text = format!("## a\nold\n## b\n{}\n", "w".repeat(9000));
        let s = overflow(&text, 1000).unwrap();
        assert_lossless(&text, &s);
        assert!(s.kept.contains(&"w".repeat(9000)));
        assert_eq!(s.moved, "## a\nold\n");
    }

    // Multi-byte text and Windows line ends survive: cuts are on line boundaries, never inside a character.
    #[test]
    fn utf8_and_crlf_text_is_moved_whole() {
        let text: String = (0..30)
            .map(|i| format!("## dia {i}\r\ncafé ☕ ação {}\r\n", "é".repeat(200)))
            .collect();
        let s = overflow(&text, 3000).unwrap();
        assert_lossless(&text, &s);
        assert_eq!(format!("{}{}", s.moved, s.kept), text);
    }

    #[test]
    fn headings_need_a_space_and_at_most_three_of_indent() {
        assert_eq!(heading_level("## a\n"), Some(2));
        assert_eq!(heading_level("   # a\n"), Some(1));
        assert_eq!(heading_level("    # code\n"), None);
        assert_eq!(heading_level("#hashtag\n"), None);
        assert_eq!(heading_level("####### seven\n"), None);
        assert_eq!(heading_level("#\n"), Some(1));
    }
}
