//! A value report as the message Telegram gets, in the server's language (`TelegramBridge::lang`). Every line is
//! printed only when the report holds its figure: a crew of terminal agents has no tokens line, a crew whose approval
//! file lost its oldest lines says from when. What an agent wrote (an error) is in the report already cut and scrubbed.
//! The same report, as JSON, is what the apps and `--json` show: this is a view of it, not a second set of numbers.

use atlas_i18n::t_in;

use super::value::Report;

/// `3h 05m`, `12m`, `45s`.
pub(crate) fn duration(s: u64) -> String {
    match (s / 3600, s % 3600 / 60) {
        (0, 0) => format!("{s}s"),
        (0, m) => format!("{m}m"),
        (h, m) => format!("{h}h {m:02}m"),
    }
}

/// `2026-12-07 08:00` on the clock of `tz` (UTC when left out or unknown).
pub(crate) fn clock(unix_s: u64, tz: Option<&str>) -> String {
    let zone = tz
        .and_then(atlas_core::time::zone)
        .unwrap_or(jiff::tz::TimeZone::UTC);
    jiff::Timestamp::from_second(i64::try_from(unix_s).unwrap_or(0))
        .unwrap_or_default()
        .to_zoned_datetime(zone)
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1_000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

/// The message of `r` for the digest called `name`.
pub(crate) fn render(lang: &'static str, name: &str, r: &Report) -> String {
    let tz = r.window.tz.as_deref();
    let mut out = vec![t_in!(
        lang,
        "crew_telegram_digest_title",
        name = name,
        from = clock(r.window.from, tz),
        until = clock(r.window.until, tz)
    )];
    if r.window.capped {
        out.push(t_in!(lang, "crew_telegram_digest_capped"));
    }
    let t = &r.tasks;
    let needs = r.needs_you.now.as_ref().map_or(0, |n| n.count);
    out.push(t_in!(
        lang,
        "crew_telegram_digest_counts",
        done = t.counts.done,
        quiet = t.counts.quiet,
        failed = t.counts.failed,
        needs = needs
    ));
    if t.counts.cancelled > 0 {
        out.push(t_in!(
            lang,
            "crew_telegram_digest_cancelled",
            n = t.counts.cancelled
        ));
    }
    if let Some(n) = t.by_source.get("delegation").filter(|n| **n > 0) {
        out.push(t_in!(lang, "crew_telegram_digest_delegated", n = *n));
    }
    if !t.failed_list.is_empty() {
        let items: Vec<String> = t
            .failed_list
            .iter()
            .map(|f| {
                let why = f
                    .error_code
                    .clone()
                    .or_else(|| f.error.clone())
                    .unwrap_or_default();
                let mut s = format!("{} ({why})", f.crewmate);
                if let Some(u) = &f.url {
                    s.push(' ');
                    s.push_str(u);
                }
                s
            })
            .collect();
        let mut line = t_in!(
            lang,
            "crew_telegram_digest_failed",
            items = items.join("; ")
        );
        if t.failed_more > 0 {
            line.push(' ');
            line.push_str(&t_in!(lang, "crew_telegram_digest_more", n = t.failed_more));
        }
        out.push(line);
    }
    if let Some(n) = r.needs_you.now.as_ref().filter(|n| n.count > 0) {
        let kinds: Vec<String> = n.by_kind.iter().map(|(k, c)| format!("{c} {k}")).collect();
        out.push(t_in!(
            lang,
            "crew_telegram_digest_needs",
            kinds = kinds.join(", "),
            age = duration(n.oldest_age_s.unwrap_or(0))
        ));
    }
    if let Some(w) = &r.work {
        if !w.prs_opened.is_empty() {
            let count = |s: &str| w.prs_opened.iter().filter(|p| p.state == s).count();
            out.push(t_in!(
                lang,
                "crew_telegram_digest_prs",
                n = w.prs_opened.len(),
                merged = count("merged"),
                closed = count("closed"),
                open = count("open"),
                unknown = count("unknown")
            ));
            out.extend(w.prs_opened.iter().map(|p| format!("  {}", p.url)));
        }
        if let Some(g) = &w.gate {
            out.push(t_in!(
                lang,
                "crew_telegram_digest_gate",
                passed = g.passed,
                failed = g.failed,
                not_run = g.not_run
            ));
        }
    }
    if let Some(d) = &r.needs_you.decided {
        out.push(t_in!(
            lang,
            "crew_telegram_digest_approvals",
            person = d.person,
            policy = d.policy,
            system = d.system,
            expired = d.expired
        ));
    }
    if let Some(s) = &r.spend {
        let total = s.tokens.input.unwrap_or(0) + s.tokens.output.unwrap_or(0);
        if s.tokens.input.is_some() || s.tokens.output.is_some() {
            out.push(t_in!(
                lang,
                "crew_telegram_digest_tokens",
                tokens = tokens(total)
            ));
        }
        if let Some(usd) = s.usd {
            out.push(t_in!(
                lang,
                "crew_telegram_digest_cost",
                usd = format!("{usd:.2}"),
                usd_turns = s.usd_turns,
                turns = s.turns
            ));
        }
    }
    if let Some(e) = r.elapsed.as_ref().filter(|e| e.tasks > 0) {
        out.push(match &e.waits {
            Some(w) => t_in!(
                lang,
                "crew_telegram_digest_time_waits",
                elapsed = duration(e.sum_s),
                n = e.tasks,
                work = duration(w.work_s),
                waited = duration(w.waited_s),
                m = w.tasks
            ),
            None => t_in!(
                lang,
                "crew_telegram_digest_time",
                elapsed = duration(e.sum_s),
                n = e.tasks
            ),
        });
    }
    if let Some(s) = &r.skipped {
        let by: u32 = s.by_reason.values().sum();
        out.push(t_in!(
            lang,
            "crew_telegram_digest_skipped",
            skipped = by,
            dropped = s.dropped,
            stops = s.budget_stops
        ));
    }
    for b in r.basis.values() {
        if let (true, Some(from)) = (b.partial, b.covered_from) {
            out.push(t_in!(
                lang,
                "crew_telegram_digest_partial",
                source = b.source,
                date = clock(from, tz)
            ));
        }
    }
    out.join("\n")
}
