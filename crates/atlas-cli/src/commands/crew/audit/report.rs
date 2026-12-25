//! What a verification prints and the exit code it ends with.

use super::*;

fn status_word(s: Status) -> String {
    match s {
        Status::Ok => t!("cmd_crew_audit_ok"),
        Status::Partial => t!("cmd_crew_audit_partial"),
        Status::Broken => t!("cmd_crew_audit_broken"),
        Status::Empty => t!("cmd_crew_audit_empty"),
    }
}

pub(super) fn print_report(log: &str, name: Option<&str>, r: &ac::Report) {
    let who = name.map_or(log.to_string(), |n| format!("{log} ({n})"));
    println!(
        "{}",
        t!(
            "cmd_crew_audit_log_line",
            log = who,
            status = status_word(r.status),
            lines = r.lines,
            first = r.first_seq.unwrap_or(0),
            last = r.last_seq.unwrap_or(0)
        )
    );
    for s in r.segments.iter().filter(|s| s.kind == "unchained") {
        println!(
            "  {}",
            t!(
                "cmd_crew_audit_unchained",
                from = s.from_seq,
                to = s.to_seq,
                sealed = s.sealed_by.map_or("-".to_string(), |b| b.to_string())
            )
        );
    }
    for b in &r.breaks {
        println!(
            "  {}",
            t!(
                "cmd_crew_audit_break",
                seq = b.seq,
                next = b.successor.unwrap_or(b.seq),
                reason = b.reason.as_str()
            )
        );
    }
}

pub(super) fn exit_for(code: i32) -> Result<()> {
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

/// The exit code once the pins are decided: a failed pin is `1`; a pin proven only part of the way (`more`) is `3` when
/// nothing worse was found, so a script never reads "verified" for a log whose tail was not reached.
pub(super) fn pin_exit(code: i32, failed: bool, checked: &[Checked]) -> i32 {
    if failed {
        1
    } else if code == 0 && checked.iter().any(|c| c.status == "more") {
        3
    } else {
        code
    }
}

/// What a failed pin says to the person.
pub(super) fn pin_sentence(status: &str, log: &str, seq: u64, since: u64) -> String {
    match status {
        "aged_out" | "too_long" => t!(
            "cmd_crew_audit_pin_unverified",
            log = log,
            seq = seq,
            since = since
        ),
        "shorter" => t!(
            "cmd_crew_audit_pin_shorter",
            log = log,
            seq = seq,
            since = since
        ),
        _ => t!(
            "cmd_crew_audit_pin_changed",
            log = log,
            seq = seq,
            since = since
        ),
    }
}
