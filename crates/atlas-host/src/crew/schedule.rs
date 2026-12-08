//! How a schedule is read: the cron parser every automation goes through, time zones, and the occurrences that
//! are due. The one ticker is `triggers::tick_schedule`; routines are schedule triggers (`triggers::migrate_routines`).

use croner::Cron;
use croner::parser::{CronParser, Seconds};
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// The one parser every schedule goes through: five fields (no seconds, no year), and the `0/15` step
/// spelling that older builds accepted (croner 4 wants `0-59/15` unless asked).
pub(crate) fn parse_cron(s: &str) -> Result<Cron, croner::errors::CronError> {
    CronParser::builder()
        .seconds(Seconds::Disallowed)
        .sloppy_ranges(true)
        .build()
        .parse(&question_marks_as_stars(s))
}

/// croner 2 read a `?` as `*` in any field, and so did the automations people saved with one (`? * * * *`,
/// `0 ?/2 * * *`); croner 4 allows `?` only in the day fields. The same schedule, spelled the way it parses:
/// a minute, hour or month field that is `?` or `?/n` becomes `*` or `*/n`. (Every other `?` spelling in those
/// fields, like `?-5` or `?,5`, never parsed in either, and stays an error.)
fn question_marks_as_stars(cron: &str) -> String {
    let mut fields: Vec<String> = cron.split_whitespace().map(str::to_string).collect();
    if fields.len() != 5 {
        return cron.to_string();
    }
    for i in [0, 1, 3] {
        if fields[i] == "?" || fields[i].starts_with("?/") {
            fields[i].replace_range(..1, "*");
        }
    }
    fields.join(" ")
}

/// Validate a cron expression using `croner`.
pub(crate) fn validate_cron(s: &str) -> Result<(), String> {
    parse_cron(s)
        .map(|_| ())
        .map_err(|e| format!("invalid cron '{s}': {e}"))
}

/// Validate an IANA time zone name of a trigger.
pub(crate) fn validate_tz(tz: &str) -> Result<(), String> {
    atlas_core::time::zone(tz)
        .map(|_| ())
        .ok_or_else(|| format!("unknown timezone: {tz}"))
}

/// The unix second of the next fire of `cron` strictly after `since_s`, on the wall clock of `tz` (an IANA
/// name; UTC when it is absent or unknown: hostd validates it on write, a file edited by hand must not crash).
/// A `since_s` no calendar holds counts as now.
pub(crate) fn next_fire_after(cron: &Cron, since_s: u64, tz: Option<&str>) -> Option<u64> {
    let zone = tz.and_then(atlas_core::time::zone).unwrap_or(TimeZone::UTC);
    let since = Timestamp::from_second(since_s as i64).unwrap_or_else(|_| Timestamp::now());
    let next = cron
        .find_next_occurrence(&since.to_zoned_datetime(zone), false)
        .ok()?;
    u64::try_from(next.timestamp().as_second()).ok()
}

#[cfg(test)]
/// Whether `cron` is due at `now_s`: its next fire after `last_s` (or the epoch) is not in the future.
pub(crate) fn is_due(cron: &Cron, last_s: Option<u64>, tz: Option<&str>, now_s: u64) -> bool {
    next_fire_after(cron, last_s.unwrap_or(0), tz).is_some_and(|next| next <= now_s)
}

/// How many due occurrences [`due_cron`] and [`due_interval`] list at most: `missed: catch_up` runs no more than
/// this many, however long hostd was off.
pub(crate) const MAX_DUE: usize = 10;

/// The occurrences of `cron` after `last_s` up to `now_s`, newest first, at most [`MAX_DUE`] of them (the newest
/// ones: a job that was off for a year has not got a year of runs to make up). `None` for `last_s`: it never ran,
/// and it is due once, now.
pub(crate) fn due_cron(cron: &Cron, last_s: Option<u64>, tz: Option<&str>, now_s: u64) -> Vec<u64> {
    let Some(last) = last_s else {
        return vec![now_s];
    };
    let zone = tz.and_then(atlas_core::time::zone).unwrap_or(TimeZone::UTC);
    let Ok(now) = Timestamp::from_second(now_s as i64) else {
        return vec![];
    };
    let mut from = now.to_zoned_datetime(zone);
    let mut inclusive = true;
    let mut due = vec![];
    while due.len() < MAX_DUE {
        let Ok(at) = cron.find_previous_occurrence(&from, inclusive) else {
            break;
        };
        let Ok(secs) = u64::try_from(at.timestamp().as_second()) else {
            break;
        };
        if secs <= last {
            break;
        }
        due.push(secs);
        from = at;
        inclusive = false;
    }
    due
}

/// The runs an interval of `every_secs` owes at `now_s`: one per whole interval since `last_s`, newest first, at most
/// [`MAX_DUE`]. Never run: one, now.
pub(crate) fn due_interval(every_secs: u64, last_s: Option<u64>, now_s: u64) -> Vec<u64> {
    let Some(last) = last_s else {
        return vec![now_s];
    };
    let every = every_secs.max(1);
    let owed = now_s.saturating_sub(last) / every;
    (1..=owed)
        .rev()
        .take(MAX_DUE)
        .map(|k| last.saturating_add(k.saturating_mul(every)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_fires_when_next_occurrence_le_now() {
        let cron = parse_cron("* * * * *").unwrap();
        assert!(
            is_due(&cron, None, None, 1_000_000),
            "cron should fire when now is far in the future"
        );
    }

    #[test]
    fn cron_does_not_fire_when_just_ran() {
        let cron = parse_cron("* * * * *").unwrap();
        // last_run = now_s - 10s; next fire is ~50s in the future
        let now_s: u64 = 1_000_060;
        assert!(
            !is_due(&cron, Some(now_s - 10), None, now_s),
            "cron should not fire again within the same minute"
        );
    }

    #[test]
    fn validate_cron_accepts_and_rejects() {
        assert!(validate_cron("* * * * *").is_ok());
        assert!(validate_cron("not a cron").is_err());
    }

    // What `tick_schedule` reads: the occurrences owed, newest first, never more than MAX_DUE, none for a job that
    // ran after them, and one, now, for a job that never ran.
    #[test]
    fn due_cron_lists_the_newest_occurrences_after_the_last_run() {
        let hourly = parse_cron("0 * * * *").unwrap();
        let noon = 1_772_366_400; // 2026-03-01T12:00:00Z
        assert_eq!(
            due_cron(&hourly, Some(noon - 3 * 3600 + 5), None, noon + 30),
            [noon, noon - 3600, noon - 7200]
        );
        assert!(due_cron(&hourly, Some(noon), None, noon + 59 * 60).is_empty());
        let minutely = parse_cron("* * * * *").unwrap();
        let due = due_cron(&minutely, Some(0), None, noon);
        assert_eq!(due.len(), MAX_DUE);
        assert_eq!(due[0], noon, "the newest ones, not the oldest");
        assert_eq!(due_cron(&minutely, None, None, noon + 7), [noon + 7]);
    }

    #[test]
    fn due_interval_owes_one_run_per_whole_interval() {
        assert!(due_interval(60, Some(1000), 1059).is_empty());
        assert_eq!(due_interval(60, Some(1000), 1060), [1060]);
        assert_eq!(due_interval(60, Some(1000), 1200), [1180, 1120, 1060]);
        assert_eq!(due_interval(60, Some(0), 100_000).len(), MAX_DUE);
        assert_eq!(due_interval(60, None, 5), [5]);
    }
}
