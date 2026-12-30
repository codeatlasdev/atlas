/// Crewmate automation triggers (hostd `Trigger` / `TriggerKind`).
library;

/// The kind discriminant of a crewmate automation trigger.
/// JSON: `{"type": "schedule", "cron": "…"}` etc. (serde tag = "type").
sealed class TriggerKind {
  const TriggerKind([this.extra = const {}]);

  /// The fields this build has no name for (and those the editor has no control for), written back untouched:
  /// saving replaces the whole automation on the server.
  final Map<String, dynamic> extra;

  factory TriggerKind.fromJson(Map<String, dynamic> j) {
    final type = j['type'] as String? ?? '';
    Map<String, dynamic> rest(Set<String> known) => {
      for (final e in j.entries)
        if (e.key != 'type' && !known.contains(e.key)) e.key: e.value,
    };
    return switch (type) {
      'schedule' => ScheduleTrigger(
        cron: j['cron'] as String? ?? '',
        extra: rest(const {'cron'}),
      ),
      'interval' => IntervalTrigger(
        everySecs: (j['every_secs'] as num?)?.toInt() ?? 60,
        extra: rest(const {'every_secs'}),
      ),
      'webhook' => WebhookTrigger(
        token: j['token'] as String? ?? '',
        extra: rest(const {'token'}),
      ),
      'github' => GithubTrigger(
        repo: j['repo'] as String? ?? '',
        events: (j['events'] as List?)?.cast<String>() ?? const [],
        extra: rest(const {'repo', 'events'}),
      ),
      'file' => FileTrigger(
        path: j['path'] as String? ?? '',
        glob: j['glob'] as String?,
        extra: rest(const {'path', 'glob'}),
      ),
      'crewmate' => CrewmateTrigger(
        fromCrewmate: j['from_crewmate'] as String? ?? '',
        on: j['on'] as String? ?? 'done',
        extra: rest(const {'from_crewmate', 'on'}),
      ),
      'service' => ServiceTrigger(
        projectDir: j['project_dir'] as String? ?? '',
        service: j['service'] as String? ?? '',
        on: j['on'] as String? ?? 'failed',
        extra: rest(const {'project_dir', 'service', 'on'}),
      ),
      // A kind a newer crew server added: kept as it came, shown read-only, sent back unchanged on save.
      _ => UnknownTrigger(Map<String, dynamic>.of(j)),
    };
  }

  Map<String, dynamic> toJson();
}

/// A trigger kind this build does not know (a newer crew server added it). The editor cannot change it, so it holds
/// the wire object whole and writes it back byte for byte: saving the list must never drop or rewrite it.
class UnknownTrigger extends TriggerKind {
  const UnknownTrigger(this.raw);
  final Map<String, dynamic> raw;
  @override
  Map<String, dynamic> toJson() => raw;
}

class ScheduleTrigger extends TriggerKind {
  const ScheduleTrigger({
    required this.cron,
    Map<String, dynamic> extra = const {},
  }) : super(extra);
  final String cron;
  @override
  Map<String, dynamic> toJson() => {...extra, 'type': 'schedule', 'cron': cron};
}

class IntervalTrigger extends TriggerKind {
  const IntervalTrigger({
    required this.everySecs,
    Map<String, dynamic> extra = const {},
  }) : super(extra);
  final int everySecs;
  @override
  Map<String, dynamic> toJson() => {
    ...extra,
    'type': 'interval',
    'every_secs': everySecs,
  };
}

class WebhookTrigger extends TriggerKind {
  const WebhookTrigger({
    required this.token,
    Map<String, dynamic> extra = const {},
  }) : super(extra);
  final String token;
  @override
  Map<String, dynamic> toJson() => {
    ...extra,
    'type': 'webhook',
    'token': token,
  };
}

class GithubTrigger extends TriggerKind {
  const GithubTrigger({
    required this.repo,
    required this.events,
    Map<String, dynamic> extra = const {},
    this.filters = const [],
  }) : super(extra);
  final String repo;
  final List<String> events;

  /// The rules the issue or PR must all pass (`field`, `op`, `value`: a list), written only when there are some.
  final List<Map<String, dynamic>> filters;

  @override
  Map<String, dynamic> toJson() => {
    ...extra,
    'type': 'github',
    'repo': repo,
    'events': events,
    if (filters.isNotEmpty) 'filters': filters,
  };
}

class FileTrigger extends TriggerKind {
  const FileTrigger({
    required this.path,
    this.glob,
    Map<String, dynamic> extra = const {},
  }) : super(extra);
  final String path;
  final String? glob;
  @override
  Map<String, dynamic> toJson() => {
    ...extra,
    'type': 'file',
    'path': path,
    if (glob != null) 'glob': glob,
  };
}

class CrewmateTrigger extends TriggerKind {
  const CrewmateTrigger({
    required this.fromCrewmate,
    required this.on,
    Map<String, dynamic> extra = const {},
  }) : super(extra);
  final String fromCrewmate;
  final String on; // 'done' | 'failed'
  @override
  Map<String, dynamic> toJson() => {
    ...extra,
    'type': 'crewmate',
    'from_crewmate': fromCrewmate,
    'on': on,
  };
}

class ServiceTrigger extends TriggerKind {
  const ServiceTrigger({
    required this.projectDir,
    required this.service,
    required this.on,
    Map<String, dynamic> extra = const {},
  }) : super(extra);
  final String projectDir;
  final String service;
  final String on; // 'failed' | 'recovered'
  @override
  Map<String, dynamic> toJson() => {
    ...extra,
    'type': 'service',
    'project_dir': projectDir,
    'service': service,
    'on': on,
  };
}

/// A crewmate automation trigger (schedule, interval, webhook, github, file, crewmate, service).
class Trigger {
  const Trigger({
    required this.id,
    required this.kind,
    required this.enabled,
    required this.prompt,
    this.lastFired,
    this.tz,
    this.nextFire,
    this.invalid,
    this.limits = Limits.none,
    this.session,
    this.sendSession = false,
    this.extra = const {},
  });

  /// Fields of the trigger this build does not know, sent back as they came.
  final Map<String, dynamic> extra;
  final String id;
  final TriggerKind kind;
  final bool enabled;
  final String prompt;
  final int? lastFired;
  final String? tz;

  /// Unix seconds of the next scheduled fire; computed by hostd on crewmate_list.
  final int? nextFire;

  /// Why hostd's cron parser refuses this schedule (one saved under an older parser): it is kept as saved and
  /// never fires until it is fixed or deleted. Computed on crewmate_list, never sent back.
  final String? invalid;

  /// The optional limits (cooldown, hourly cap, missed-run policy, quiet): fields of the trigger on the wire.
  /// `crewmate_triggers_set` replaces the whole automation, so a build that did not carry them back would take
  /// every limit off at the first edit.
  final Limits limits;

  /// `fresh`, `continue` or `per_subject` (#1063, #1323): a task of this automation starts a conversation of its own, or
  /// resumes the one of its last task, or of the latest task about the same issue. Null: it follows its crewmate. A word this build does not know is kept and sent back as it was.
  final String? session;

  /// The editor showed the session choice (the server has `crew_session`): [session] goes with the trigger even when it is
  /// null, which is how a stored rule is taken away. Otherwise hostd keeps what it has.
  final bool sendSession;

  factory Trigger.fromJson(Map<String, dynamic> j) => Trigger(
    id: j['id'] as String? ?? '',
    kind: TriggerKind.fromJson((j['kind'] as Map).cast<String, dynamic>()),
    enabled: j['enabled'] as bool? ?? true,
    prompt: j['prompt'] as String? ?? '',
    lastFired: (j['last_fired'] as num?)?.toInt(),
    tz: j['tz'] as String?,
    nextFire: (j['next_fire'] as num?)?.toInt(),
    invalid: j['invalid'] as String?,
    limits: Limits.fromJson(j),
    session: j['session'] as String?,
    extra: {
      for (final e in j.entries)
        if (!_known.contains(e.key)) e.key: e.value,
    },
  );

  static const _known = {
    'id',
    'kind',
    'enabled',
    'prompt',
    'last_fired',
    'tz',
    'next_fire',
    'invalid',
    'session',
    'cooldown_s',
    'max_per_hour',
    'max_queued',
    'missed',
    'quiet_ok',
    'read_only',
    'actions',
    'card_timeout_minutes',
  };

  Map<String, dynamic> toJson() => {
    ...extra,
    'id': id,
    'kind': kind.toJson(),
    'enabled': enabled,
    'prompt': prompt,
    if (lastFired != null) 'last_fired': lastFired,
    if (tz != null) 'tz': tz,
    // An automation of a kind this build does not know goes back as the server wrote it: only the limits it had.
    ...(kind is UnknownTrigger ? limits.toSetJson() : limits.toJson()),
    // Sent only when set or when it was: an automation this build cannot edit goes back as it came. `null` takes a rule away.
    if (session != null || sendSession) 'session': session,
  };

  Trigger copyWith({
    bool? enabled,
    String? prompt,
    TriggerKind? kind,
    String? tz,
    Limits? limits,
    String? Function()? session,
  }) => Trigger(
    id: id,
    kind: kind ?? this.kind,
    enabled: enabled ?? this.enabled,
    prompt: prompt ?? this.prompt,
    lastFired: lastFired,
    tz: tz ?? this.tz,
    nextFire: nextFire,
    invalid: invalid,
    limits: limits ?? this.limits,
    session: session != null ? session() : this.session,
    sendSession: sendSession,
    extra: extra,
  );
}

/// What a schedule or an interval does about runs that came due while the server was off.
enum MissedPolicy {
  /// Nothing runs for what was missed; the next run on time does.
  skip,

  /// One run, however many were missed (what absent means).
  runOnce,

  /// One run for each occurrence that was missed.
  catchUp;

  String get wire => switch (this) {
    // i18n-ignore: the wire value of the policy
    MissedPolicy.skip => 'skip',
    MissedPolicy.runOnce => 'run_once',
    MissedPolicy.catchUp => 'catch_up',
  };

  /// A value this build does not know is the default, never an error: the server decides what it means.
  static MissedPolicy of(String? wire) => switch (wire) {
    'skip' => MissedPolicy.skip,
    'catch_up' => MissedPolicy.catchUp,
    _ => MissedPolicy.runOnce,
  };
}

/// The optional limits of an automation (#690): all absent until the owner sets them.
class Limits {
  const Limits({
    this.cooldownS,
    this.maxPerHour,
    this.maxQueued,
    this.missed = MissedPolicy.runOnce,
    this.quietOk = false,
    this.readOnly = false,
    this.actionsOn = true,
    this.cardTimeoutMinutes,
  });

  static const none = Limits();

  /// The shortest time between two runs it starts, in seconds.
  final int? cooldownS;

  /// The most runs it starts in any hour.
  final int? maxPerHour;

  /// The most runs of this automation waiting in the queue; absent is the default of its kind (one for a schedule,
  /// an interval and an after-crewmate automation, none for the event kinds).
  final int? maxQueued;

  /// Only a schedule or an interval has one; the default is [MissedPolicy.runOnce].
  final MissedPolicy missed;

  /// The agent may end a run with nothing to report and notify nobody.
  final bool quietOk;

  /// Every task it starts is read-only: hostd refuses each call that changes a file or reaches outside the work tree, in every
  /// permission mode.
  final bool readOnly;

  /// `false` (`actions: false`): nobody answers this automation's tasks, so its agent is told not to ask.
  final bool actionsOn;

  /// Minutes a card of its tasks waits before it expires and the task ends; absent is the server's 30, `0` is no
  /// limit of its own.
  final int? cardTimeoutMinutes;

  factory Limits.fromJson(Map<String, dynamic> j) => Limits(
    cooldownS: (j['cooldown_s'] as num?)?.toInt(),
    maxPerHour: (j['max_per_hour'] as num?)?.toInt(),
    maxQueued: (j['max_queued'] as num?)?.toInt(),
    missed: MissedPolicy.of(j['missed'] as String?),
    quietOk: j['quiet_ok'] as bool? ?? false,
    readOnly: j['read_only'] as bool? ?? false,
    actionsOn: j['actions'] as bool? ?? true,
    cardTimeoutMinutes: (j['card_timeout_minutes'] as num?)?.toInt(),
  );

  /// Always all of them: hostd keeps the stored limits of an automation that mentions none of them (a phone from before
  /// them drops what it does not know), so a limit that is not set is sent as `null`, which is how one is cleared.
  Map<String, dynamic> toJson() => {
    'cooldown_s': cooldownS,
    'max_per_hour': maxPerHour,
    'max_queued': maxQueued,
    'missed': missed == MissedPolicy.runOnce ? null : missed.wire,
    'quiet_ok': quietOk,
    'read_only': readOnly,
    'actions': actionsOn ? null : false,
    'card_timeout_minutes': cardTimeoutMinutes,
  };

  /// Only what is set (an automation this build cannot edit goes back byte for byte).
  Map<String, dynamic> toSetJson() => {
    if (cooldownS != null) 'cooldown_s': cooldownS,
    if (maxPerHour != null) 'max_per_hour': maxPerHour,
    if (maxQueued != null) 'max_queued': maxQueued,
    if (missed != MissedPolicy.runOnce) 'missed': missed.wire,
    if (quietOk) 'quiet_ok': true,
    if (readOnly) 'read_only': true,
    if (!actionsOn) 'actions': false,
    if (cardTimeoutMinutes != null) 'card_timeout_minutes': cardTimeoutMinutes,
  };

  Limits copyWith({
    int? Function()? cooldownS,
    int? Function()? maxPerHour,
    int? Function()? maxQueued,
    MissedPolicy? missed,
    bool? quietOk,
    bool? readOnly,
    bool? actionsOn,
    int? Function()? cardTimeoutMinutes,
  }) => Limits(
    cooldownS: cooldownS != null ? cooldownS() : this.cooldownS,
    maxPerHour: maxPerHour != null ? maxPerHour() : this.maxPerHour,
    maxQueued: maxQueued != null ? maxQueued() : this.maxQueued,
    missed: missed ?? this.missed,
    quietOk: quietOk ?? this.quietOk,
    readOnly: readOnly ?? this.readOnly,
    actionsOn: actionsOn ?? this.actionsOn,
    cardTimeoutMinutes: cardTimeoutMinutes != null
        ? cardTimeoutMinutes()
        : this.cardTimeoutMinutes,
  );
}
