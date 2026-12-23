/// Pure utilities for crewmate automations: cron ↔ builder conversion,
/// human-readable trigger descriptions, and next-fire descriptions.
/// No side-effects; safe to import in tests.
library;

import 'package:intl/intl.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

// ─── Schedule spec ────────────────────────────────────────────────────────────

/// Day-of-week indices: 0 = Sun … 6 = Sat (matches cron DOW).
class ScheduleSpec {
  const ScheduleSpec({
    required this.days,
    required this.hour,
    required this.minute,
  });
  final List<int> days;
  final int hour;
  final int minute;
}

// ─── cron ↔ builder ──────────────────────────────────────────────────────────

/// Parse a "m h * * dow" cron into a [ScheduleSpec], or null for unsupported
/// patterns (non-standard fields, step expressions, multiple ranges, etc.).
ScheduleSpec? scheduleFromCron(String cron) {
  final parts = cron.trim().split(RegExp(r'\s+'));
  if (parts.length != 5) return null;
  final min = parts[0];
  final hour = parts[1];
  final dom = parts[2];
  final month = parts[3];
  final dow = parts[4];

  if (dom != '*' || month != '*') return null;

  // minute + hour must be simple integers
  if (!RegExp(r'^\d+$').hasMatch(min) || !RegExp(r'^\d+$').hasMatch(hour)) {
    return null;
  }
  final minuteN = int.parse(min);
  final hourN = int.parse(hour);
  if (hourN < 0 || hourN > 23 || minuteN < 0 || minuteN > 59) return null;

  List<int> days;
  if (dow == '*') {
    days = [0, 1, 2, 3, 4, 5, 6];
  } else if (RegExp(r'^\d+$').hasMatch(dow)) {
    final d = int.parse(dow);
    if (d < 0 || d > 6) return null;
    days = [d];
  } else if (RegExp(r'^\d+-\d+$').hasMatch(dow)) {
    final ab = dow.split('-').map(int.parse).toList();
    final a = ab[0];
    final b = ab[1];
    if (a > b || a < 0 || b > 6) return null;
    days = List.generate(b - a + 1, (i) => a + i);
  } else if (RegExp(r'^[\d,]+$').hasMatch(dow)) {
    final ds = dow.split(',').map(int.parse).toList();
    if (ds.any((d) => d < 0 || d > 6)) return null;
    days = ds;
  } else {
    return null;
  }

  return ScheduleSpec(days: days, hour: hourN, minute: minuteN);
}

/// Produce a canonical "m h * * dow" cron string from a [ScheduleSpec].
String cronFromSchedule(ScheduleSpec spec) {
  final sorted = [...spec.days]..sort();
  String dow;
  if (sorted.length == 7) {
    dow = '*';
  } else if (sorted.length == 1) {
    dow = '${sorted[0]}';
  } else {
    // Prefer compact range when contiguous
    var contiguous = true;
    for (var i = 1; i < sorted.length; i++) {
      if (sorted[i] != sorted[i - 1] + 1) {
        contiguous = false;
        break;
      }
    }
    dow = contiguous ? '${sorted.first}-${sorted.last}' : sorted.join(',');
  }
  return '${spec.minute} ${spec.hour} * * $dow';
}

// ─── human-readable descriptions ─────────────────────────────────────────────

String? _githubEventPhrase(AppLocalizations l, String event) => switch (event) {
  'pr_opened' => l.mobile_crew_automations_automations_pr_opened,
  'pr_review_requested' =>
    l.mobile_crew_automations_automations_review_requested,
  'issue_opened' => l.mobile_crew_automations_automations_issue_opened,
  'ci_failed' => l.mobile_crew_automations_automations_ci_fails,
  'ci_passed' => l.mobile_crew_automations_automations_ci_passes,
  'pr_synchronize' => l.mobile_crew_automations_automations_commits_pushed_pr,
  'release' => l.mobile_crew_automations_automations_release_published,
  'mention' => l.mobile_crew_automations_automations_mentioned,
  'issue_assigned' => l.mobile_crew_automations_automations_issue_assigned,
  'pr_review_comment' =>
    l.mobile_crew_automations_automations_pr_gets_review_comment,
  'issue_comment' =>
    l.mobile_crew_automations_automations_someone_comments_issue_pr,
  'workflow_run' => l.mobile_crew_automations_automations_workflow_finishes,
  'deployment_status' => l.mobile_crew_automations_automations_deploy_finishes,
  _ => null,
};

/// The abbreviated weekday of cron day [d] (0 = Sunday) in [l]'s language: "Mon", "seg.".
String weekdayAbbreviation(AppLocalizations l, int d) =>
    // 1 January 2023 was a Sunday.
    DateFormat.E(l.localeName).format(DateTime(2023, 1, 1 + d));

/// The time of day as the schedule shows it: 24-hour, "09:00".
String _clock(AppLocalizations l, int hour, int minute) =>
    DateFormat.Hm(l.localeName).format(DateTime(2023, 1, 1, hour, minute));

/// Produce a human-readable one-liner for a [TriggerKind].
/// Pass [tz] to append the timezone to schedule descriptions. [unknown] is the catalog's "Update Atlas to see this",
/// said for a trigger kind or a GitHub event this build does not know.
String describeTrigger(
  AppLocalizations l,
  TriggerKind kind, {
  String? tz,
  String unknown = '',
}) {
  return switch (kind) {
    ScheduleTrigger(:final cron) => () {
      final spec = scheduleFromCron(cron);
      if (spec != null) {
        final sorted = [...spec.days]..sort();
        final String dayLabel;
        if (sorted.length == 7) {
          dayLabel = l.mobile_crew_automations_schedule_fields_every_day;
        } else if (sorted.length == 5 && sorted.join(',') == '1,2,3,4,5') {
          dayLabel = l.mobile_crew_automations_schedule_fields_weekdays;
        } else if (sorted.length == 2 && sorted.join(',') == '0,6') {
          dayLabel = l.mobile_crew_automations_automations_weekends;
        } else {
          dayLabel = sorted.map((d) => weekdayAbbreviation(l, d)).join(', ');
        }
        final timeLabel = _clock(l, spec.hour, spec.minute);
        final tzNote = tz != null ? ' ($tz)' : '';
        return l.mobile_crew_automations_automations_at(
          dayLabel,
          timeLabel,
          tzNote,
        );
      }
      return l.mobile_crew_automations_automations_custom(cron);
    }(),
    IntervalTrigger(:final everySecs) => () {
      if (everySecs < 60) {
        return l.mobile_crew_automations_automations_every_s(everySecs);
      }
      final m = everySecs ~/ 60;
      if (everySecs < 3600 && everySecs % 60 == 0) {
        return l.mobile_crew_automations_automations_every_minutes(m);
      }
      final h = everySecs ~/ 3600;
      if (everySecs % 3600 == 0) {
        return l.mobile_crew_automations_automations_every_hours(h);
      }
      return l.mobile_crew_automations_automations_every_h_m(
        everySecs ~/ 3600,
        (everySecs % 3600) ~/ 60,
      );
    }(),
    WebhookTrigger() => l.mobile_crew_chat_trigger_webhook,
    GithubTrigger(:final events, :final repo) => () {
      if (kind.extra['pr'] case final int n) {
        return l.mobile_crew_prs_watching(n, repo);
      }
      final phrases = events
          .map((e) => _githubEventPhrase(l, e) ?? unknown)
          .toList();
      final String list;
      if (phrases.isEmpty) {
        list = '';
      } else if (phrases.length == 1) {
        list = phrases[0];
      } else {
        list = l.mobile_crew_automations_automations_list_or(
          phrases.sublist(0, phrases.length - 1).join(', '),
          phrases.last,
        );
      }
      return l.mobile_crew_automations_automations_when(list, repo);
    }(),
    FileTrigger(:final glob, :final path) =>
      l.mobile_crew_automations_automations_when_changes(glob ?? path),
    CrewmateTrigger(:final fromCrewmate, :final on) =>
      on == 'done'
          ? l.mobile_crew_automations_automations_when_finishes(fromCrewmate)
          : l.mobile_crew_automations_automations_when_fails(fromCrewmate),
    ServiceTrigger(:final service, :final on) =>
      on == 'failed'
          ? l.mobile_crew_automations_automations_when_service_fails(service)
          : l.mobile_crew_automations_automations_when_service_recovers(
              service,
            ),
    UnknownTrigger() => unknown,
  };
}

/// Describe when the next fire will occur relative to [now].
/// [nextFire] is unix seconds; [now] is a [DateTime].
String describeNext(AppLocalizations l, int nextFire, DateTime now) {
  final fire = DateTime.fromMillisecondsSinceEpoch(nextFire * 1000);
  final timeStr = _clock(l, fire.hour, fire.minute);

  if (fire.year == now.year && fire.month == now.month && fire.day == now.day) {
    return l.mobile_crew_automations_automations_today_at(timeStr);
  }
  final tomorrow = now.add(const Duration(days: 1));
  if (fire.year == tomorrow.year &&
      fire.month == tomorrow.month &&
      fire.day == tomorrow.day) {
    return l.mobile_crew_automations_automations_tomorrow_at(timeStr);
  }
  // Further out: the weekday abbreviation, then the time.
  return l.mobile_crew_automations_automations_weekday_at(
    DateFormat.E(l.localeName).format(fire),
    timeStr,
  );
}
