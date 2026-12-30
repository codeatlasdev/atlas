/// What the automation editor is editing: the fields of every trigger kind, the kind
/// picked, and the [Trigger] they add up to. A draft starts from an existing trigger (an
/// edit) or from the defaults (a new one).
library;

import 'dart:convert';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automations.dart';

enum AutomationKind {
  schedule,
  interval,
  github,
  file,
  crewmate,
  service,

  /// A trigger the phone cannot change (a webhook, a kind it does not know): never offered, only ever kept.
  other;

  String labelIn(AppLocalizations l) => switch (this) {
    schedule => l.mobile_crew_automations_automation_draft_schedule,
    interval => l.mobile_crew_automations_automation_draft_interval,
    // i18n-ignore: a product name
    github => 'GitHub',
    file => l.mobile_crew_automations_automation_draft_file,
    crewmate =>
      l.mobile_crew_automations_automation_draft_after_another_crewmate,
    service => l.mobile_crew_automations_automation_draft_service,
    other => l.mobile_crew_unknown_update,
  };

  static AutomationKind of(TriggerKind k) => switch (k) {
    ScheduleTrigger() => AutomationKind.schedule,
    IntervalTrigger() => AutomationKind.interval,
    WebhookTrigger() || UnknownTrigger() => AutomationKind.other,
    GithubTrigger() => AutomationKind.github,
    FileTrigger() => AutomationKind.file,
    CrewmateTrigger() => AutomationKind.crewmate,
    ServiceTrigger() => AutomationKind.service,
  };
}

/// The fields a rule of a GitHub automation can test, and the operators each takes (hostd refuses any other:
/// `triggers/github_filter.rs`). The words for them are in the catalog (`GithubFields`).
const githubRuleFields = <String, List<String>>{
  'labels': ['any_of', 'none_of'],
  'author': ['is_one_of', 'none_of'],
  'title': ['contains', 'starts_with'],
  'draft': ['is'],
  'head_branch': ['starts_with', 'is_one_of'],
  'base_branch': ['is_one_of', 'starts_with'],
  'workflow': ['is_one_of', 'none_of'],
  'conclusion': ['is_one_of', 'none_of'],
  'environment': ['is_one_of', 'none_of'],
  'state': ['is_one_of', 'none_of'],
};

/// The rules only one event has a subject for: the sheet offers them while that event is ticked (or a rule already
/// uses them).
const githubRuleEvents = <String, String>{
  'workflow': 'workflow_run',
  'conclusion': 'workflow_run',
  'environment': 'deployment_status',
  'state': 'deployment_status',
};

/// One rule as typed: the alternatives of its value are separated by commas.
class GithubRuleDraft {
  GithubRuleDraft({
    this.field = 'labels',
    this.op = 'any_of',
    String value = '',
  }) : value = TextEditingController(text: value);

  /// A rule as hostd sends it (`value` is a list, or one string from another client).
  factory GithubRuleDraft.fromJson(Map<String, dynamic> j) {
    final v = j['value'];
    return GithubRuleDraft(
      field: j['field'] as String? ?? 'labels',
      op: j['op'] as String? ?? 'any_of',
      value: v is List ? v.join(', ') : '${v ?? ''}',
    );
  }

  String field;
  String op;
  final TextEditingController value;

  List<String> get values => [
    for (final v in value.text.split(','))
      if (v.trim().isNotEmpty) v.trim(),
  ];

  /// Every rule has a value, and a draft rule is `true` or `false`.
  bool get valid => field == 'draft'
      ? values.length == 1 && (values[0] == 'true' || values[0] == 'false')
      : values.isNotEmpty;

  Map<String, dynamic> toJson() => {'field': field, 'op': op, 'value': values};
}

class AutomationDraft {
  AutomationDraft(this.existing) {
    final ex = existing;
    kind = ex != null ? AutomationKind.of(ex.kind) : AutomationKind.schedule;
    prompt.text = ex?.prompt ?? '';

    if (ex?.kind case ScheduleTrigger(:final cron)) {
      final spec = scheduleFromCron(cron);
      if (spec != null) {
        days = List.of(spec.days);
        hour = spec.hour;
        minute = spec.minute;
      } else {
        useCustomCron = true;
        customCron.text = cron;
      }
    }

    if (ex?.kind case IntervalTrigger(:final everySecs)) {
      intervalSecs = everySecs;
    }
    intervalMinutes.text = '${intervalSecs ~/ 60}';

    if (ex?.kind case GithubTrigger(:final repo, :final events)) {
      githubRepo.text = repo;
      githubEvents
        ..clear()
        ..addAll(events);
      final rules = switch (ex!.kind) {
        GithubTrigger(:final extra) => extra['filters'],
        _ => null,
      };
      final days = switch (ex.kind) {
        GithubTrigger(:final extra) => extra['follow_days'],
        _ => null,
      };
      if (days is int) githubFollowDays.text = '$days';
      if (rules is List) {
        githubRules.addAll([
          for (final r in rules)
            if (r is Map) GithubRuleDraft.fromJson(r.cast<String, dynamic>()),
        ]);
      }
    }

    if (ex?.kind case FileTrigger(:final path, :final glob)) {
      filePath.text = path;
      fileGlob.text = glob ?? '';
    }

    if (ex?.kind case CrewmateTrigger(fromCrewmate: final from, :final on)) {
      fromCrewmate.text = from;
      crewmateOn = on;
    }

    if (ex?.kind case ServiceTrigger(service: final name, :final on)) {
      service.text = name;
      serviceOn = on;
    }

    final limits = ex?.limits ?? Limits.none;
    _initialCooldownS = limits.cooldownS;
    cooldownMinutes.text = limits.cooldownS == null
        ? ''
        : '${(limits.cooldownS! / 60).ceil()}';
    _initialCooldownText = cooldownMinutes.text;
    maxPerHour.text = limits.maxPerHour == null ? '' : '${limits.maxPerHour}';
    maxQueued.text = limits.maxQueued == null ? '' : '${limits.maxQueued}';
    missed = limits.missed;
    quietOk = limits.quietOk;
    readOnly = limits.readOnly;
    session = ex?.session;
    actionsOn = limits.actionsOn;
    cardTimeout.text = limits.cardTimeoutMinutes == null
        ? ''
        : '${limits.cardTimeoutMinutes}';
    if (ex != null && kind != AutomationKind.other) {
      _loadedKind = jsonEncode(_typedKind().toJson());
    }
  }

  /// What the fields of the existing kind said before anyone typed.
  String? _loadedKind;

  final Trigger? existing;
  late AutomationKind kind;

  // Schedule
  List<int> days = [1, 2, 3, 4, 5];
  int hour = 9;
  int minute = 0;
  bool useCustomCron = false;
  final customCron = TextEditingController();

  // Interval
  int intervalSecs = 3600;
  final intervalMinutes = TextEditingController();

  // GitHub
  final githubRepo = TextEditingController();
  final githubEvents = <String>{'pr_opened'};
  final githubRules = <GithubRuleDraft>[];

  /// Days a finished task's issue or PR keeps starting tasks (`issue_comment`); empty is the server's 7.
  final githubFollowDays = TextEditingController();

  // File
  final filePath = TextEditingController();
  final fileGlob = TextEditingController();

  // Crewmate
  final fromCrewmate = TextEditingController();
  String crewmateOn = 'done';

  // Service
  final service = TextEditingController();
  String serviceOn = 'failed';

  // Prompt (shared)
  final prompt = TextEditingController();

  // Limits (shared): what is typed is minutes and runs; empty is no limit.
  final cooldownMinutes = TextEditingController();
  final maxPerHour = TextEditingController();
  final maxQueued = TextEditingController();
  MissedPolicy missed = MissedPolicy.runOnce;
  bool quietOk = false;
  bool readOnly = false;

  /// `fresh`, `continue`, `per_subject` or null (as the crewmate), and whether the server takes it (`crew_session`).
  String? session;
  bool sessionEnabled = false;

  /// May the agent ask a person (cards, questions)? Off: hostd tells it nobody answers.
  bool actionsOn = true;

  /// Minutes a card waits before it expires; empty is the server's default, `0` no limit of its own.
  final cardTimeout = TextEditingController();

  int? _initialCooldownS;
  String _initialCooldownText = '';

  void dispose() {
    customCron.dispose();
    intervalMinutes.dispose();
    githubRepo.dispose();
    githubFollowDays.dispose();
    for (final r in githubRules) {
      r.value.dispose();
    }
    filePath.dispose();
    fileGlob.dispose();
    fromCrewmate.dispose();
    service.dispose();
    prompt.dispose();
    cooldownMinutes.dispose();
    maxPerHour.dispose();
    maxQueued.dispose();
    cardTimeout.dispose();
  }

  /// A limit that is typed is a whole number of at least 1 (empty: none).
  static bool _wholeOrEmpty(String text) {
    final t = text.trim();
    if (t.isEmpty) return true;
    final n = int.tryParse(t);
    return n != null && n >= 1;
  }

  bool get limitsValid =>
      _wholeOrEmpty(cooldownMinutes.text) &&
      _wholeOrEmpty(maxPerHour.text) &&
      _wholeOrEmpty(maxQueued.text) &&
      _zeroOrWholeOrEmpty(cardTimeout.text);

  /// The card limit may also be `0` (no limit of its own).
  static bool _zeroOrWholeOrEmpty(String text) {
    final t = text.trim();
    if (t.isEmpty) return true;
    final n = int.tryParse(t);
    return n != null && n >= 0;
  }

  /// Only a schedule or an interval has a missed-run policy.
  bool get hasMissedPolicy =>
      kind == AutomationKind.schedule || kind == AutomationKind.interval;

  /// How many runs of this automation hostd lets wait when [maxQueued] is empty: one for a schedule, an interval and
  /// an after-crewmate chain (a round that finds the last one still waiting adds nothing), none (`null`) for the
  /// kinds whose every event is its own and for a schedule or interval that runs every missed occurrence.
  int? get defaultQueued {
    if (kind == AutomationKind.crewmate) return 1;
    if (hasMissedPolicy) return missed == MissedPolicy.catchUp ? null : 1;
    return null;
  }

  /// The limits as typed. A cooldown that is not a whole number of minutes (set elsewhere) and was not touched
  /// goes back as it was, not rounded.
  Limits buildLimits() {
    final minutes = int.tryParse(cooldownMinutes.text.trim());
    final cooldown = cooldownMinutes.text.trim() == _initialCooldownText
        ? _initialCooldownS
        : (minutes == null ? null : minutes * 60);
    return Limits(
      cooldownS: cooldown,
      maxPerHour: int.tryParse(maxPerHour.text.trim()),
      maxQueued: int.tryParse(maxQueued.text.trim()),
      missed: hasMissedPolicy ? missed : MissedPolicy.runOnce,
      quietOk: quietOk,
      readOnly: readOnly,
      actionsOn: actionsOn,
      cardTimeoutMinutes: int.tryParse(cardTimeout.text.trim()),
    );
  }

  /// The trigger kind to save. The existing one comes back as it was while its fields are untouched: the form
  /// cannot say everything (a cron it respells, 90 seconds, a kind it has no fields for).
  TriggerKind buildKind() {
    final old = existing?.kind;
    if (old != null && kind == AutomationKind.other) return old;
    final typed = _typedKind();
    return old != null && jsonEncode(typed.toJson()) == _loadedKind
        ? old
        : typed;
  }

  TriggerKind _typedKind() {
    final old = existing?.kind;
    final extra = old != null && AutomationKind.of(old) == kind
        ? old.extra
        : const <String, dynamic>{};
    return switch (kind) {
      AutomationKind.schedule =>
        useCustomCron
            ? ScheduleTrigger(cron: customCron.text.trim(), extra: extra)
            : ScheduleTrigger(
                cron: cronFromSchedule(
                  ScheduleSpec(days: days, hour: hour, minute: minute),
                ),
                extra: extra,
              ),
      AutomationKind.interval => () {
        final m = int.tryParse(intervalMinutes.text.trim()) ?? 60;
        return IntervalTrigger(everySecs: max(60, m * 60), extra: extra);
      }(),
      AutomationKind.github => GithubTrigger(
        repo: githubRepo.text.trim(),
        events: githubEvents.toList(),
        // What the sheet has no control for comes back untouched (see GithubTrigger.extra).
        extra: {...extra}
          ..remove('filters')
          ..remove('follow_days')
          ..addAll({
            'follow_days': ?int.tryParse(githubFollowDays.text.trim()),
          }),
        filters: [for (final r in githubRules) r.toJson()],
      ),
      AutomationKind.file => FileTrigger(
        path: filePath.text.trim(),
        glob: fileGlob.text.trim().isNotEmpty ? fileGlob.text.trim() : null,
        extra: extra,
      ),
      AutomationKind.crewmate => CrewmateTrigger(
        fromCrewmate: fromCrewmate.text.trim(),
        on: crewmateOn,
        extra: extra,
      ),
      AutomationKind.other => throw StateError('kept, never typed'),
      AutomationKind.service => ServiceTrigger(
        projectDir: old is ServiceTrigger ? old.projectDir : '',
        service: service.text.trim(),
        on: serviceOn,
        extra: extra,
      ),
    };
  }

  /// The fields a rule can test now: those of an event that is not ticked are left out, unless a rule has one.
  List<String> ruleFieldsFor(String current) => [
    for (final f in githubRuleFields.keys)
      if (githubRuleEvents[f] == null ||
          f == current ||
          githubEvents.contains(githubRuleEvents[f]) ||
          githubRules.any((r) => r.field == f))
        f,
  ];

  /// Whether a rule of [field] is typed (the default of `conclusion` and `state` holds while none is).
  bool hasRule(String field) => githubRules.any((r) => r.field == field);

  /// A new rule starts on what the ticked events are about: the workflow of a run, the environment of a deploy.
  GithubRuleDraft newRule() {
    final field = githubEvents.contains('workflow_run') && !hasRule('workflow')
        ? 'workflow'
        : githubEvents.contains('deployment_status') && !hasRule('environment')
        ? 'environment'
        : 'labels';
    return GithubRuleDraft(field: field, op: githubRuleFields[field]!.first);
  }

  /// The reply window is empty or a whole number of days up to a year (hostd refuses more).
  bool get followDaysValid {
    final t = githubFollowDays.text.trim();
    final d = int.tryParse(t);
    return t.isEmpty || (d != null && d >= 0 && d <= 365);
  }

  /// A prompt and the fields of the picked kind are filled in.
  bool get valid {
    if (prompt.text.trim().isEmpty || !limitsValid) return false;
    return switch (kind) {
      AutomationKind.schedule =>
        useCustomCron ? customCron.text.trim().isNotEmpty : days.isNotEmpty,
      AutomationKind.interval => true,
      AutomationKind.github =>
        githubRepo.text.trim().isNotEmpty &&
            githubEvents.isNotEmpty &&
            githubRules.every((r) => r.valid) &&
            followDaysValid,
      AutomationKind.file => filePath.text.trim().isNotEmpty,
      AutomationKind.crewmate => fromCrewmate.text.trim().isNotEmpty,
      AutomationKind.service => service.text.trim().isNotEmpty,
      AutomationKind.other => true,
    };
  }

  /// The trigger to save: an edited one keeps everything the sheet does not show.
  Trigger toTrigger() {
    final ex = existing;
    // A new trigger, or one that changed kind without a zone, takes the device's.
    var tz = ex?.tz;
    if (tz == null && (ex == null || AutomationKind.of(ex.kind) != kind)) {
      final device = DateTime.now().timeZoneName; // device zone name fallback
      if (device.isNotEmpty) tz = device;
    }
    return Trigger(
      id: ex?.id ?? DateTime.now().millisecondsSinceEpoch.toString(),
      kind: buildKind(),
      enabled: ex?.enabled ?? true,
      prompt: prompt.text.trim(),
      lastFired: ex?.lastFired,
      tz: tz,
      limits: buildLimits(),
      session: session,
      sendSession: sessionEnabled,
      extra: ex?.extra ?? const {},
    );
  }
}
