/// Text for the crew list: when a crewmate last spoke, what it said in one plain line, and
/// its job tag (ports of `fmtTime`, `roleTag` in `apps/desktop/src/lib/crew/`).
library;

import 'package:intl/intl.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';

/// How long ago [tsSeconds] was. `crewmate_list`'s `last.ts` is in SECONDS (hostd `now_s()`); read as
/// milliseconds it was 1970, so every row said "20748d".
String crewTimeAgo(AppLocalizations l, int tsSeconds, DateTime now) {
  if (tsSeconds <= 0) return '';
  final at = DateTime.fromMillisecondsSinceEpoch(tsSeconds * 1000);
  final d = now.difference(at);
  if (d.inSeconds < 60) return l.mobile_crew_misc_crew_text_now;
  if (d.inMinutes < 60) {
    return l.mobile_crew_misc_crew_text_minutes_short(d.inMinutes);
  }
  if (d.inHours < 24) {
    return l.mobile_crew_misc_crew_text_hours_short(d.inHours);
  }
  if (d.inDays == 1) return l.mobile_crew_misc_crew_text_yesterday_word;
  if (d.inDays < 7) return l.mobile_crew_misc_crew_text_days_short(d.inDays);
  return at.year == now.year
      ? DateFormat.MMMd(l.localeName).format(at)
      : DateFormat.yMMMd(l.localeName).format(at);
}

/// Clock time of a task (`ts`, seconds), with the day when it is not today.
String crewChatTime(AppLocalizations l, int tsSeconds, DateTime now) {
  if (tsSeconds <= 0) return '';
  final at = DateTime.fromMillisecondsSinceEpoch(tsSeconds * 1000);
  final hm = DateFormat.Hm(l.localeName).format(at);
  final today = DateTime(now.year, now.month, now.day);
  final day = DateTime(at.year, at.month, at.day);
  final days = today.difference(day).inDays;
  if (days == 0) return hm;
  if (days == 1) return l.mobile_crew_misc_crew_text_yesterday(hm);
  if (days < 7) {
    return l.mobile_crew_misc_crew_text_weekday_time(
      DateFormat.E(l.localeName).format(at),
      hm,
    );
  }
  return l.mobile_crew_misc_crew_text_date_time(
    crewTimeAgo(l, tsSeconds, now),
    hm,
  );
}

/// The local day of a task time (seconds), for grouping a thread by day.
DateTime crewDayOf(int tsSeconds) {
  final at = DateTime.fromMillisecondsSinceEpoch(tsSeconds * 1000);
  return DateTime(at.year, at.month, at.day);
}

/// The day separator above a day's first message: "Today, November 12" / "Hoje, 12 de novembro" (the date is
/// the language's own format; the year only when it is not this one).
String crewDayLabel(AppLocalizations l, int tsSeconds, DateTime now) {
  final day = crewDayOf(tsSeconds);
  final today = DateTime(now.year, now.month, now.day);
  final date = day.year == now.year
      ? DateFormat.MMMMd(l.localeName).format(day)
      : DateFormat.yMMMMd(l.localeName).format(day);
  return switch (today.difference(day).inDays) {
    0 => l.mobile_crew_misc_crew_text_today(date),
    1 => l.mobile_crew_misc_crew_text_yesterday_2(date),
    _ => date,
  };
}

/// Clock time inside a bubble (seconds): the day is on the separator above.
String crewClock(AppLocalizations l, int tsSeconds) =>
    DateFormat.Hm(l.localeName)
        .format(DateTime.fromMillisecondsSinceEpoch(tsSeconds * 1000));

/// How long a running task has been at it (`started_at`, seconds).
String crewElapsed(int startedSeconds, DateTime now) {
  final d = now.difference(
    DateTime.fromMillisecondsSinceEpoch(startedSeconds * 1000),
  );
  if (d.isNegative || d.inSeconds < 60) return '${d.inSeconds.clamp(0, 59)}s';
  if (d.inMinutes < 60) return '${d.inMinutes}m';
  return '${d.inHours}h ${d.inMinutes % 60}m';
}

/// A reply as one plain line: no markdown marks, links reduced to their text, bare URLs kept
/// short. The list showed raw `- **Estado:** #14 (https...`.
String crewPreview(String markdown) {
  var s = markdown;
  s = s.replaceAllMapped(RegExp(r'!?\[([^\]]*)\]\([^)]*\)'), (m) => m[1]!);
  s = s.replaceAll(RegExp(r'\(?https?://[^\s)]+\)?'), '');
  s = s.replaceAll(RegExp(r'```[a-z]*'), ' ');
  s = s.replaceAll(RegExp(r'(\*\*|__|\*|_|`|~~)'), '');
  s = s.replaceAll(
    RegExp(r'^\s*(#{1,6}\s+|>\s*|[-*+]\s+|\d+\.\s+)', multiLine: true),
    '',
  );
  s = s.replaceAll(RegExp(r'\s+'), ' ').trim();
  return s;
}

/// A short job tag from the role: the part before a colon (`Reviewer: checks PRs`), or a
/// CamelCase first word. Empty when the role has none.
String crewRoleTag(String role) {
  if (role.isEmpty) return '';
  final colon = role.indexOf(':');
  if (colon != -1) {
    final before = role.substring(0, colon).trim();
    if (before.isNotEmpty && before.length <= 20) return before;
  }
  final first = role.trim().split(RegExp(r'\s+')).first;
  if (first.length <= 15 &&
      RegExp(r'^[A-Z]').hasMatch(first) &&
      RegExp(r'[A-Z]').hasMatch(first.substring(1))) {
    return first;
  }
  return '';
}
