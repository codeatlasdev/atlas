/// Models of the crew operations the desktop has in Settings and the phone now has too: the audit
/// (`crewmate_audit` / `crew_audit`), token usage (`crewmate_usage`), engine limits (`engine_limits`),
/// crew settings (`crew_settings_get` / `crew_settings_set`) and cron routines (`crewmate_routine_set`).
/// Shapes are hostd's; `test/crew_ops_contract_test.dart` reads the real replies as fixtures. Plain Dart.
library;

import 'dart:convert';

import 'package:atlas_mobile/core/protocol/agent_registry.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

// ─── audit ────────────────────────────────────────────────────────────────────

/// The desktop's filter groups of the audit kinds (`apps/desktop/src/lib/crew/settings/audit.ts`).
enum AuditGroup {
  tools,
  approvals,
  tasks,
  config;

  String labelIn(AppLocalizations l) => switch (this) {
    tools => l.mobile_crew_run_tools_title,
    approvals => l.mobile_crew_audit_crew_ops_models_approvals,
    tasks => l.mobile_crew_audit_crew_ops_models_tasks,
    config => l.mobile_app_settings,
  };
}

/// Every kind hostd writes for a crewmate and its filter group.
const _auditGroups = <String, AuditGroup>{
  'tool_call': AuditGroup.tools,
  'tool_result': AuditGroup.tools,
  'approval_asked': AuditGroup.approvals,
  'approval_decision': AuditGroup.approvals,
  'approval_mode_changed': AuditGroup.approvals,
  'task_queued': AuditGroup.tasks,
  'task_started': AuditGroup.tasks,
  'task_finished': AuditGroup.tasks,
  'config_changed': AuditGroup.config,
  'secret_set': AuditGroup.config,
  'secret_read': AuditGroup.config,
  'memory_changed': AuditGroup.config,
  'profile_changed': AuditGroup.config,
  'engine_login_started': AuditGroup.config,
};

/// The name of an audit kind in the app's language; a kind this app does not know shows as hostd wrote it.
String auditKindLabelIn(AppLocalizations l, String kind) => switch (kind) {
  'tool_call' => l.mobile_crew_audit_crew_ops_models_tool_call,
  'tool_result' => l.mobile_crew_audit_kind_tool_result,
  'approval_asked' => l.mobile_crew_audit_crew_ops_models_approval_asked,
  'approval_decision' => l.mobile_crew_audit_crew_ops_models_approval_decided,
  'approval_mode_changed' => l.mobile_crew_audit_kind_mode_changed,
  'task_queued' => l.mobile_crew_audit_crew_ops_models_task_queued,
  'task_started' => l.mobile_crew_audit_crew_ops_models_task_started,
  'task_finished' => l.mobile_crew_audit_crew_ops_models_task_finished,
  'config_changed' => l.mobile_crew_audit_crew_ops_models_setting_changed,
  'secret_set' => l.mobile_crew_audit_crew_ops_models_secret_set,
  'secret_read' => l.mobile_crew_audit_kind_secret_read,
  'memory_changed' => l.mobile_crew_audit_kind_memory_changed,
  'profile_changed' => l.mobile_crew_audit_kind_profile_changed,
  'engine_login_started' => l.mobile_crew_audit_crew_ops_models_sign_started,
  // `full_bypass_decision` is its name in logs up to 1.5.0-alpha.33.
  'bypass_decision' || 'full_bypass_decision' => l.mobile_crew_mode_bypass,
  _ => kind,
};

const _listMax = 120;
String _clip(String s) =>
    s.length > _listMax ? '${s.substring(0, _listMax)}…' : s;

/// What hostd says it left out of an event: a tool input too large to keep in it (`tool_input_omitted`, `{bytes, sha256}`).
/// A field only hostd writes: an input an agent shaped like it is an input, and `tool_input` itself is never looked into
/// for it.
class ApprovalInputOmitted {
  const ApprovalInputOmitted(this.bytes, this.sha256);
  final int bytes;
  final String sha256;

  /// The start of the digest, what a person can compare with the audit.
  String get digest => sha256.length > 12 ? sha256.substring(0, 12) : sha256;

  /// Null when [json] is not what hostd writes (absent, or of another shape).
  static ApprovalInputOmitted? tryParse(Object? json) {
    if (json is Map && json['bytes'] is int && json['sha256'] is String) {
      return ApprovalInputOmitted(
        json['bytes'] as int,
        json['sha256'] as String,
      );
    }
    return null;
  }
}

/// The sentence for an input hostd did not keep (an audit line): its size and the start of its digest. Null when
/// [omitted] is not hostd's field.
String? approvalOmittedText(Object? omitted, AppLocalizations l) {
  final o = ApprovalInputOmitted.tryParse(omitted);
  return o == null
      ? null
      : l.mobile_crew_approval_input_too_large(o.bytes, o.digest);
}

/// A tool's input as one line: a lone string argument as is (a command, a path), else compact JSON. An input hostd left
/// out is named by its size and digest.
String _inputText(Object? input, Object? omitted, AppLocalizations l) {
  final tooLarge = approvalOmittedText(omitted, l);
  if (tooLarge != null) return tooLarge;
  if (input == null) return '';
  if (input is String) return input;
  if (input is Map && input.length == 1 && input.values.first is String) {
    return input.values.first as String;
  }
  return jsonEncode(input);
}

/// Who answered an approval, readable: `desktop`, `phone:<node>`, `telegram:<chat>`, `none`.
String _answerer(AppLocalizations l, String? by) {
  if (by == null || by.isEmpty || by == 'none') {
    return l.mobile_crew_audit_answer_nobody;
  }
  if (by.startsWith('phone:')) {
    final node = by.substring(6);
    return l.mobile_crew_audit_answer_phone(
      node.length > 8 ? node.substring(0, 8) : node,
    );
  }
  if (by.startsWith('telegram:')) {
    return l.mobile_crew_audit_answer_telegram(by.substring(9));
  }
  return l.mobile_crew_audit_answer_by(by);
}

/// A device a person used, readable: `desktop`, `phone:<node>`, `telegram:<chat>`.
String _device(AppLocalizations l, String device) {
  if (device.startsWith('phone:')) {
    final node = device.substring(6);
    return l.mobile_crew_audit_device_phone(
      node.length > 8 ? node.substring(0, 8) : node,
    );
  }
  if (device.startsWith('telegram:')) {
    return l.mobile_crew_audit_device_telegram(device.substring(9));
  }
  return device;
}

/// Who changed something, readable. `actor` is hostd's actor object (`crew/actor.rs`) or, from an older server,
/// a plain string.
String _actor(AppLocalizations l, Object? actor) {
  if (actor is String) {
    return actor == 'owner'
        ? l.mobile_crew_audit_actor_owner
        : _device(l, actor);
  }
  if (actor is Map) {
    switch (actor['kind']) {
      case 'person':
        final device = actor['device'];
        return device is String
            ? l.mobile_crew_audit_actor_person(_device(l, device))
            : l.mobile_crew_audit_actor_owner;
      case 'policy':
        return l.mobile_crew_audit_actor_policy('${actor['id']}');
      case 'agent':
        return l.mobile_crew_audit_actor_agent;
      default:
        return '${actor['id'] ?? '?'}';
    }
  }
  return l.mobile_crew_audit_actor_owner;
}

/// A mode as a person reads it; a value this build does not know shows as sent.
String _modeName(AppLocalizations l, Object? wire) {
  final mode = PermissionMode.tryParse(wire);
  return switch (mode) {
    PermissionMode.ask => l.mobile_crew_mode_ask,
    PermissionMode.edits => l.mobile_crew_mode_edits,
    PermissionMode.bypass => l.mobile_crew_mode_bypass,
    null => '${wire ?? '?'}',
  };
}

/// Who asked for a sign-in, readable: `desktop`, `phone:<node>`, `telegram:<chat>`.
String _requester(AppLocalizations l, String? by) {
  if (by == null || by.isEmpty) {
    return l.mobile_crew_audit_crew_ops_models_by_someone;
  }
  if (by.startsWith('phone:')) {
    final node = by.substring(6);
    return l.mobile_crew_audit_crew_ops_models_from_phone(
      node.length > 8 ? node.substring(0, 8) : node,
    );
  }
  if (by.startsWith('telegram:')) {
    return l.mobile_crew_audit_crew_ops_models_from_telegram_chat(
      by.substring(9),
    );
  }
  return l.mobile_crew_audit_requester_from(by);
}

/// One line of the audit log: the common keys plus whatever the kind adds.
class AuditEntry {
  const AuditEntry(this.raw);

  /// The entry as hostd sent it; everything else reads from here.
  final Map<String, dynamic> raw;

  factory AuditEntry.fromJson(Map<String, dynamic> j) => AuditEntry(j);

  int get seq => (raw['seq'] as num).toInt();
  int get ts => (raw['ts'] as num).toInt();
  String get kind => raw['kind'] as String;
  String? get crewmateId => raw['crewmate_id'] as String?;
  String? get taskId => raw['task_id'] as String?;
  AuditGroup? get group => _auditGroups[kind];

  /// One line for the list (what the desktop shows), in the app's language.
  String summaryIn(AppLocalizations l) {
    String s(String k) => raw[k] as String? ?? '';
    switch (kind) {
      case 'tool_call':
        final input = _inputText(
          raw['tool_input'],
          raw['tool_input_omitted'],
          l,
        );
        final name = raw['tool_name'] as String? ?? '?';
        return _clip(input.isEmpty ? name : '$name: $input');
      case 'tool_result':
        final digest = '${raw['result_digest'] ?? ''}';
        return l.mobile_crew_audit_tool_result(
          raw['tool_name'] as String? ?? '?',
          digest.length > 12 ? digest.substring(0, 12) : digest,
        );
      case 'approval_asked':
        final input = _inputText(
          raw['tool_input'],
          raw['tool_input_omitted'],
          l,
        );
        final name = raw['tool_name'] as String? ?? '?';
        if (raw['reasked_after_restart'] == true) {
          return _clip(l.mobile_crew_audit_asked_again(name, input));
        }
        return _clip(
          input.isEmpty
              ? l.mobile_crew_audit_asked_to_run(name)
              : l.mobile_crew_audit_asked_to_run_input(name, input),
        );
      case 'approval_decision':
        // `source` says what decided; a person's answer (an older server's `by`) names the device.
        final tool =
            raw['tool'] as String? ??
            raw['tool_name'] as String? ??
            l.mobile_crew_audit_a_tool;
        final answer = switch (raw['source']) {
          'mode' => l.mobile_crew_audit_answer_mode,
          'grant' => l.mobile_crew_audit_answer_grant,
          'rail' => l.mobile_crew_audit_answer_rail,
          // Logs of a hostd up to 1.5.0-alpha.33.
          'full_bypass' => l.mobile_crew_mode_bypass,
          'timeout' => _answerer(l, null),
          'policy' when raw['rule'] is String =>
            l.mobile_crew_audit_actor_policy(raw['rule'] as String),
          // The person, as the actor says it (the owner, on a device), not only the device.
          _ when (raw['actor'] as Map?)?['kind'] == 'person' => _actor(
            l,
            raw['actor'],
          ),
          _ => _answerer(l, (raw['device'] ?? raw['by']) as String?),
        };
        if (raw['source'] == 'timeout') {
          return l.mobile_crew_audit_decision_timed_out(tool, answer);
        }
        return switch (raw['decision']) {
          'allow' => l.mobile_crew_audit_decision_allowed(tool, answer),
          'deny' => l.mobile_crew_audit_decision_denied(tool, answer),
          'timeout' => l.mobile_crew_audit_decision_timed_out(tool, answer),
          _ => l.mobile_crew_audit_decision_decided(tool, answer),
        };
      case 'approval_mode_changed':
        return l.mobile_crew_audit_mode_changed(
          _modeName(l, raw['from']),
          _modeName(l, raw['to']),
          _answerer(l, raw['device'] as String?),
        );
      case 'task_queued':
        final src = raw['source'] as String? ?? '?';
        return _clip(l.mobile_crew_audit_task_queued_line(src, s('prompt')));
      case 'task_started':
        return _clip(l.mobile_crew_audit_task_started_line(s('prompt')));
      case 'task_finished':
        final err = raw['error'];
        final state = '${raw['state'] ?? '?'}';
        return err == null
            ? l.mobile_crew_audit_task_finished_line(state)
            : l.mobile_crew_audit_task_finished_error(state, '$err');
      case 'config_changed':
        return _clip(
          l.mobile_crew_audit_config_changed_line(
            '${raw['field'] ?? '?'}',
            jsonEncode(raw['from']),
            jsonEncode(raw['to']),
          ),
        );
      case 'secret_set':
        return l.mobile_crew_audit_secret_set_line('${raw['name'] ?? '?'}');
      case 'secret_read':
        return l.mobile_crew_audit_secret_read_line('${raw['name'] ?? '?'}');
      case 'memory_changed':
        return l.mobile_crew_audit_memory_changed(
          raw['bytes'] ?? 0,
          _actor(l, raw['actor']),
        );
      case 'profile_changed':
        final fields = raw['fields'];
        return l.mobile_crew_audit_profile_changed(
          fields is List ? fields.join(', ') : '',
          _actor(l, raw['by']),
        );
      // The crew-wide log.
      case 'paused':
        return l.mobile_crew_audit_crew_ops_models_crew_paused;
      case 'resumed':
        return l.mobile_crew_audit_crew_ops_models_crew_resumed;
      case 'crewmate_created':
        return l.mobile_crew_audit_crewmate_created('${raw['name'] ?? '?'}');
      case 'crewmate_deleted':
        return l.mobile_crew_audit_crewmate_deleted('${raw['name'] ?? '?'}');
      case 'engine_login_started':
        return l.mobile_crew_audit_engine_login_line(
          '${raw['engine'] ?? '?'}',
          _requester(l, raw['by'] as String?),
        );
      default:
        return kind;
    }
  }

  /// What Copy puts on the clipboard: the time, then the whole entry (nothing is shortened).
  String get copyText =>
      '${DateTime.fromMillisecondsSinceEpoch(ts * 1000, isUtc: true).toIso8601String()}\n'
      '${const JsonEncoder.withIndent('  ').convert(raw)}';
}

/// The entries of a `crewmate_audit` / `crew_audit` reply, newest first as hostd sends them. A reply
/// without them (an older server) or a malformed row gives none.
List<AuditEntry> parseAudit(Map<String, dynamic> reply) {
  final rows = reply['entries'];
  if (rows is! List) return const [];
  return [
    for (final r in rows)
      if (r is Map && r['seq'] is num && r['ts'] is num && r['kind'] is String)
        AuditEntry.fromJson(r.cast<String, dynamic>()),
  ];
}

/// Only the entries of one group (`null` = all).
List<AuditEntry> filterAudit(List<AuditEntry> entries, AuditGroup? group) =>
    group == null
    ? entries
    : [
        for (final e in entries)
          if (e.group == group) e,
      ];

// ─── usage ────────────────────────────────────────────────────────────────────

class UsageRecord {
  const UsageRecord({
    required this.ts,
    this.engine,
    this.model,
    this.inputTokens,
    this.outputTokens,
    this.cacheRead,
    this.cacheWrite,
    this.costUsd,
    this.durationMs,
    this.crewmateId,
  });

  final int ts;
  final String? engine;
  final String? model;
  final int? inputTokens;
  final int? outputTokens;
  final int? cacheRead;
  final int? cacheWrite;
  final double? costUsd;
  final int? durationMs;
  final String? crewmateId;

  factory UsageRecord.fromJson(Map<String, dynamic> j) => UsageRecord(
    ts: (j['ts'] as num?)?.toInt() ?? 0,
    engine: j['engine'] as String?,
    model: j['model'] as String?,
    inputTokens: (j['input_tokens'] as num?)?.toInt(),
    outputTokens: (j['output_tokens'] as num?)?.toInt(),
    cacheRead: (j['cache_read'] as num?)?.toInt(),
    cacheWrite: (j['cache_write'] as num?)?.toInt(),
    costUsd: (j['cost_usd'] as num?)?.toDouble(),
    durationMs: (j['duration_ms'] as num?)?.toInt(),
    crewmateId: j['crewmate_id'] as String?,
  );

  int get tokens => (inputTokens ?? 0) + (outputTokens ?? 0);
}

List<UsageRecord> parseUsage(Map<String, dynamic> reply) {
  final rows = reply['records'];
  if (rows is! List) return const [];
  return [
    for (final r in rows)
      if (r is Map) UsageRecord.fromJson(r.cast<String, dynamic>()),
  ];
}

/// Tokens (and cost) since local midnight, 7 days ago and 30 days ago.
class UsageTotals {
  const UsageTotals({
    required this.today,
    required this.week,
    required this.month,
    required this.cost,
  });
  final int today;
  final int week;
  final int month;

  /// Cost of the records in the month, the ones that reported one.
  final double cost;
}

const usageDays = 30;

UsageTotals usageTotals(List<UsageRecord> records, DateTime now) {
  final midnight = DateTime(now.year, now.month, now.day);
  int since(DateTime from) => records
      .where((r) => r.ts * 1000 >= from.millisecondsSinceEpoch)
      .fold(0, (sum, r) => sum + r.tokens);
  final monthAgo = now.subtract(const Duration(days: usageDays));
  return UsageTotals(
    today: since(midnight),
    week: since(now.subtract(const Duration(days: 7))),
    month: since(monthAgo),
    cost: records
        .where((r) => r.ts * 1000 >= monthAgo.millisecondsSinceEpoch)
        .fold(0.0, (sum, r) => sum + (r.costUsd ?? 0)),
  );
}

/// Tokens per day for the last 30 days, oldest first (the last bucket is "now" back to 24 h ago).
List<int> usageBuckets(List<UsageRecord> records, DateTime now) {
  const dayMs = 24 * 60 * 60 * 1000;
  final b = List<int>.filled(usageDays, 0);
  for (final r in records) {
    final idx = ((now.millisecondsSinceEpoch - r.ts * 1000) / dayMs).floor();
    if (idx >= 0 && idx < usageDays) b[usageDays - 1 - idx] += r.tokens;
  }
  return b;
}

/// 1234 → "1.2k", 2 500 000 → "2.5M"; below 1000 the plain number.
String fmtTokens(int n) {
  if (n >= 1000000) return '${(n / 1000000).toStringAsFixed(1)}M';
  if (n >= 1000) return '${(n / 1000).toStringAsFixed(1)}k';
  return '$n';
}

// ─── engine limits ────────────────────────────────────────────────────────────

/// `engine_limits`: what each engine CLI exposes about its quota. Today none does, and hostd says so.
class EngineLimits {
  const EngineLimits({required this.message, required this.limits});
  final String message;

  /// Engine → what it reported, as readable JSON text.
  final Map<String, String> limits;

  factory EngineLimits.fromJson(Map<String, dynamic> j) => EngineLimits(
    message: j['message'] as String? ?? '',
    limits: {
      for (final e in ((j['limits'] as Map?) ?? const {}).entries)
        e.key as String: e.value is String
            ? e.value as String
            : const JsonEncoder.withIndent('  ').convert(e.value),
    },
  );
}

// ─── crew settings ────────────────────────────────────────────────────────────

/// `crew_settings_get`: the crew-wide reply summary switch and its model (null = hostd's default), the mode new
/// crewmates start in and whether any crewmate may use Bypass.
class CrewSettings {
  const CrewSettings({
    required this.shortReplies,
    this.shortRepliesModel,
    this.defaultMode = PermissionMode.ask,
    this.allowBypass = true,
    this.allowFullBypass,
    this.memoryBudget,
    this.planHoldPct,
    this.knowsPlanHold = false,
  });
  final bool shortReplies;
  final String? shortRepliesModel;

  /// `default_approval`: the mode a new crewmate starts in (hostd falls back to Ask when Bypass is taken away).
  final PermissionMode defaultMode;

  /// `allow_bypass`: off takes every crewmate that can ask out of Bypass and hides it from every control.
  final bool allowBypass;

  /// Only a hostd up to 1.5.0-alpha.33 answers `allow_full_bypass`: see [wireMode]. Null from a newer one.
  final bool? allowFullBypass;

  /// `memory_budget`: what the caps of the agents that can run at once add up to, next to the server's memory.
  /// Null from a hostd that predates it.
  final MemoryBudget? memoryBudget;

  /// `plan_hold_pct` (#1267): automations are skipped above this share of the plan; null: off.
  final int? planHoldPct;

  /// Whether the server has the rule: an older hostd sends no `plan_hold_pct`, and is sent none.
  final bool knowsPlanHold;

  factory CrewSettings.fromJson(Map<String, dynamic> j) => CrewSettings(
    shortReplies: j['short_replies'] as bool? ?? true,
    shortRepliesModel: j['short_replies_model'] as String?,
    defaultMode:
        PermissionMode.tryParse(j['default_approval']) ?? PermissionMode.ask,
    allowBypass: j['allow_bypass'] as bool? ?? true,
    allowFullBypass: j['allow_full_bypass'] as bool?,
    memoryBudget: switch (j['memory_budget']) {
      final Map<String, dynamic> b => MemoryBudget.fromJson(b),
      _ => null,
    },
    planHoldPct: (j['plan_hold_pct'] as num?)?.toInt(),
    knowsPlanHold: j.containsKey('plan_hold_pct'),
  );

  CrewSettings copyWith({
    bool? shortReplies,
    PermissionMode? defaultMode,
    bool? allowBypass,
    bool? allowFullBypass,
  }) => CrewSettings(
    shortReplies: shortReplies ?? this.shortReplies,
    shortRepliesModel: shortRepliesModel,
    defaultMode: defaultMode ?? this.defaultMode,
    allowBypass: allowBypass ?? this.allowBypass,
    allowFullBypass: allowFullBypass ?? this.allowFullBypass,
    memoryBudget: memoryBudget,
    planHoldPct: planHoldPct,
    knowsPlanHold: knowsPlanHold,
  );

  /// The `crew_settings_set` args; an empty model clears it (hostd falls back to the default). [was] is what the server
  /// has: towards an old one, only what the person changed is turned into its two modes and two switches.
  Map<String, dynamic> toArgs({CrewSettings? was}) {
    final old = was?.allowFullBypass != null;
    return {
      'short_replies': shortReplies,
      'short_replies_model': (shortRepliesModel ?? '').isEmpty
          ? null
          : shortRepliesModel,
      if (!old || defaultMode != was!.defaultMode)
        'default_approval': wireMode(defaultMode, was?.allowFullBypass),
      if (was == null || allowBypass != was.allowBypass)
        'allow_bypass': allowBypass,
      // An old server's two switches are our one: Bypass off must leave no crewmate running unasked.
      if (old && allowBypass != was!.allowBypass)
        'allow_full_bypass': allowBypass,
      if (knowsPlanHold) 'plan_hold_pct': planHoldPct ?? 0,
    };
  }
}

/// `memory_budget` of `crew_settings_get` (#807): the caps of the agents that can run at once, added up, in bytes;
/// the server's memory (null where hostd cannot read it); whether the sum is over it.
class MemoryBudget {
  const MemoryBudget({required this.capsSum, this.memTotal, this.over = false});
  final int capsSum;
  final int? memTotal;
  final bool over;

  factory MemoryBudget.fromJson(Map<String, dynamic> j) => MemoryBudget(
    capsSum: (j['caps_sum'] as num?)?.toInt() ?? 0,
    memTotal: (j['mem_total'] as num?)?.toInt(),
    over: j['over'] as bool? ?? false,
  );

  /// `1.5 GiB`, `512 MiB`: the unit symbols are the same in every language.
  static String bytes(int n) {
    const gib = 1 << 30, mib = 1 << 20;
    if (n >= gib) {
      final g = n / gib;
      return g == g.roundToDouble()
          // i18n-ignore: a unit symbol, the same in every language
          ? '${g.round()} GiB'
          // i18n-ignore: a unit symbol, the same in every language
          : '${g.toStringAsFixed(1)} GiB';
    }
    // i18n-ignore: a unit symbol, the same in every language
    return '${(n / mib).round()} MiB';
  }
}

// ─── engine sign-in ───────────────────────────────────────────────────────────

/// The engines a crew server can sign in (every built-in agent), in the order the settings list shows them.
final engineLabels = <String, String>{
  for (final a in builtinAgents) a.id: a.label,
};

/// One account of an engine on a crew server, as `crew_engine_status` lists it (#1266): the default sign-in the crew user
/// had (`default`, no label) or an added subscription / API key account. Never carries a key.
class EngineAccount {
  const EngineAccount({
    required this.id,
    required this.label,
    required this.isApiKey,
    required this.isDefault,
    required this.state,
    this.reason,
    this.holdUntil,
    this.holdKnown = false,
  });

  final String id;

  /// Empty for the default sign-in.
  final String label;
  final bool isApiKey;
  final bool isDefault;

  /// `signed_in`, `needs_signin`, `not_installed` or `unknown`.
  final String state;
  final String? reason;

  /// Unix seconds an account at its plan limit is tried again, and whether the engine said it (else an estimate).
  final int? holdUntil;
  final bool holdKnown;

  factory EngineAccount.fromJson(Map<String, dynamic> j) {
    final hold = j['hold'];
    return EngineAccount(
      id: j['id'].toString(),
      label: j['label'] as String? ?? '',
      isApiKey: j['kind'] == 'api_key',
      isDefault: j['default'] == true,
      state: j['state'] as String? ?? 'unknown',
      reason: j['reason'] as String?,
      holdUntil: hold is Map ? (hold['until'] as num?)?.toInt() : null,
      holdKnown: hold is Map && hold['known'] == true,
    );
  }

  /// Held at its plan limit at [nowSeconds].
  bool atLimit(int nowSeconds) => holdUntil != null && holdUntil! > nowSeconds;

  bool needsSignin(int nowSeconds) => state == 'needs_signin';
}

/// One row of `crew_engine_status`: `state` is `signed_in`, `needs_signin`, `not_installed` or `unknown`
/// (the check did not answer); `reason` is the auth error a failed task reported, when that flipped it.
/// [accounts] are the engine's accounts when it takes several (claude, codex; else empty).
class EngineStatus {
  const EngineStatus({
    required this.engine,
    required this.state,
    this.reason,
    this.accounts = const [],
    this.isolated = false,
  });
  final String engine;
  final String state;
  final String? reason;
  final List<EngineAccount> accounts;

  /// The server runs each crewmate as its own Linux user: an account is signed in per crewmate, not here.
  final bool isolated;

  factory EngineStatus.fromJson(
    Map<String, dynamic> j, {
    bool isolated = false,
  }) => EngineStatus(
    engine: j['engine'] as String,
    state: j['state'] as String,
    reason: j['reason'] as String?,
    accounts: j['accounts_supported'] == true
        ? [
            for (final a in (j['accounts'] as List? ?? const []))
              if (a is Map) EngineAccount.fromJson(a.cast<String, dynamic>()),
          ]
        : const [],
    isolated: isolated,
  );

  String get label => engineLabels[engine] ?? engine;
  bool get needsSignin => state == 'needs_signin';

  /// The engine takes several accounts on this server.
  bool get takesAccounts => accounts.isNotEmpty;

  /// What the row says under the name.
  String textIn(AppLocalizations l) => switch (state) {
    'signed_in' => l.mobile_crew_accounts_state_ready,
    'needs_signin' => l.mobile_crew_accounts_state_needs_signin,
    'not_installed' => l.mobile_crew_accounts_state_not_installed,
    _ => l.mobile_crew_audit_crew_ops_models_could_not_check,
  };
}

/// The `engines` of a `crew_engine_status` reply: the ones the phone knows in [engineLabels] order, then any
/// engine a newer hostd adds, in the order it sent them (the sort is by a key that includes the position).
List<EngineStatus> parseEngineStatus(Map<String, dynamic> data) {
  final isolated = data['isolated'] == true;
  final rows = [
    for (final r in (data['engines'] as List? ?? const []))
      if (r is Map)
        EngineStatus.fromJson(r.cast<String, dynamic>(), isolated: isolated),
  ];
  final order = engineLabels.keys.toList();
  int rank(EngineStatus s) {
    final i = order.indexOf(s.engine);
    return i < 0 ? order.length : i;
  }

  final keyed = [
    for (var i = 0; i < rows.length; i++) (rank(rows[i]), i, rows[i]),
  ]..sort((a, b) => a.$1 != b.$1 ? a.$1.compareTo(b.$1) : a.$2.compareTo(b.$2));
  return [for (final k in keyed) k.$3];
}

/// One window of a plan, as the engine said it (`crew_plan_usage`, #1267).
class PlanWindow {
  const PlanWindow({
    required this.name,
    required this.usedPct,
    this.resetsAt,
    this.provider,
  });

  /// `5h`, `week`, `month` or `<hours>h`.
  final String name;
  final int usedPct;

  /// Unix seconds; null when the engine does not say.
  final int? resetsAt;
  final String? provider;
}

/// The plan reading of one engine account. Without [windows] there is no number to show, and [reason] says why.
class PlanReading {
  const PlanReading({
    required this.engine,
    required this.account,
    required this.label,
    required this.state,
    required this.windows,
    this.crewmates = const [],
    this.reason,
    this.readAt,
  });

  final String engine;
  final String account;
  final String label;

  /// `ok`, `stale` or `not_available`.
  final String state;
  final List<PlanWindow> windows;

  /// The crewmates whose next task runs on this account.
  final List<String> crewmates;
  final String? reason;
  final int? readAt;

  factory PlanReading.fromJson(Map<String, dynamic> j) {
    final state = j['state'] as String? ?? 'not_available';
    return PlanReading(
      engine: j['engine'].toString(),
      account: j['account'].toString(),
      label: j['label'] as String? ?? '',
      // A state this app does not know shows no number.
      state: state,
      reason: j['reason'] as String?,
      crewmates: [
        for (final id in (j['crewmates'] as List? ?? const [])) '$id',
      ],
      readAt: (j['read_at'] as num?)?.toInt(),
      windows: [
        if (state == 'ok' || state == 'stale')
          for (final w in (j['windows'] as List? ?? const []))
            if (w is Map && w['name'] is String && w['used_pct'] is num)
              PlanWindow(
                name: w['name'] as String,
                usedPct: (w['used_pct'] as num).toInt(),
                resetsAt: (w['resets_at'] as num?)?.toInt(),
                provider: w['provider'] as String?,
              ),
      ],
    );
  }

  String get engineName => engineLabels[engine] ?? engine;
}

/// The share of a window a warning starts at; hostd's one report uses the same.
const planHighPct = 90;

/// The fullest window, at [planHighPct] or more, of the account [crewmateId]'s next task runs on; null below it.
int? planHigh(List<PlanReading> readings, String crewmateId) {
  for (final r in readings) {
    if (!r.crewmates.contains(crewmateId)) continue;
    var top = 0;
    for (final w in r.windows) {
      if (w.usedPct > top) top = w.usedPct;
    }
    return top >= planHighPct ? top : null;
  }
  return null;
}

/// The `readings` of a `crew_plan_usage` reply (or push).
List<PlanReading> parsePlanUsage(Map<String, dynamic> data) => [
  for (final r in (data['readings'] as List? ?? const []))
    if (r is Map) PlanReading.fromJson(r.cast<String, dynamic>()),
];

/// The `crew_engine_login` reply: the terminal to open.
class EngineLogin {
  const EngineLogin({required this.engine, required this.pty});
  final String engine;
  final String pty;

  factory EngineLogin.fromJson(Map<String, dynamic> j) =>
      EngineLogin(engine: j['engine'] as String, pty: j['pty'] as String);
}

// ─── AG-UI ────────────────────────────────────────────────────────────────────

/// One token of the AG-UI endpoint, as a list shows it: never its secret.
class AguiToken {
  const AguiToken({
    required this.id,
    required this.name,
    required this.prefix,
    required this.canAct,
    required this.trusted,
    this.endUserStreams,
    this.endUserRuns,
    this.lastUsed,
  });
  final String id;
  final String name;
  final String prefix;

  /// The `act` scope (start runs, answer cards); else it only watches.
  final bool canAct;
  final bool trusted;

  /// One person's open streams and runs an hour, when the token is an app's for people outside the crew (`end_users`);
  /// null for any other token.
  final int? endUserStreams;
  final int? endUserRuns;
  bool get forEndUsers => endUserStreams != null && endUserRuns != null;

  /// Seconds since the epoch; null while no client used it.
  final int? lastUsed;

  factory AguiToken.fromJson(Map<String, dynamic> j) => AguiToken(
    id: j['id'] as String? ?? '',
    name: j['name'] as String? ?? '',
    prefix: j['prefix'] as String? ?? '',
    canAct: (j['scopes'] as List?)?.contains('act') ?? false,
    trusted: j['trusted'] == true,
    endUserStreams: j['end_users'] == true
        ? (j['end_user_streams'] as num?)?.toInt()
        : null,
    endUserRuns: j['end_users'] == true
        ? (j['end_user_runs'] as num?)?.toInt()
        : null,
    lastUsed: (j['last_used'] as num?)?.toInt(),
  );
}

/// The `crew_agui_get` reply: where the endpoint listens (null `addr` while it does not) and its live tokens.
class AguiEndpoint {
  const AguiEndpoint({this.addr, this.tokens = const []});
  final String? addr;
  final List<AguiToken> tokens;

  factory AguiEndpoint.fromJson(Map<String, dynamic> j) {
    final l = (j['listener'] as Map?)?.cast<String, dynamic>() ?? const {};
    return AguiEndpoint(
      addr: l['running'] == true ? l['addr'] as String? : null,
      tokens: [
        for (final t in (j['tokens'] as List? ?? const []))
          if (t is Map && t['revoked'] != true)
            AguiToken.fromJson(t.cast<String, dynamic>()),
      ],
    );
  }
}

/// The `crew_agui_engine_get` reply: the host of a crewmate's remote agent and how its last run went. Never the
/// credential, never the full address (a path can carry a secret).
class AguiEngine {
  const AguiEngine({this.host, this.ok, this.code});
  final String? host;

  /// Null while it never ran.
  final bool? ok;
  final String? code;

  factory AguiEngine.fromJson(Map<String, dynamic> j) {
    final s = (j['status'] as Map?)?.cast<String, dynamic>();
    return AguiEngine(
      host: j['configured'] == true ? j['host'] as String? : null,
      ok: s?['ok'] as bool?,
      code: s?['code'] as String?,
    );
  }
}

// ─── routines ─────────────────────────────────────────────────────────────────

/// A cron routine of a crewmate: a prompt it runs on a schedule (`source: "routine"`).
class Routine {
  const Routine({
    required this.id,
    required this.cron,
    required this.prompt,
    required this.enabled,
    this.lastRun,
    this.invalid,
  });

  factory Routine.create({
    required String id,
    required String cron,
    required String prompt,
  }) => Routine(id: id, cron: cron, prompt: prompt, enabled: true);

  final String id;
  final String cron;
  final String prompt;
  final bool enabled;
  final int? lastRun;

  /// Why hostd's cron parser refuses this schedule (one saved under an older parser): it is kept as saved and
  /// never runs until it is fixed or deleted. Computed on crewmate_list, never sent back.
  final String? invalid;

  factory Routine.fromJson(Map<String, dynamic> j) => Routine(
    id: j['id'] as String? ?? '',
    cron: j['cron'] as String? ?? '',
    prompt: j['prompt'] as String? ?? '',
    enabled: j['enabled'] as bool? ?? true,
    lastRun: (j['last_run'] as num?)?.toInt(),
    invalid: j['invalid'] as String?,
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'cron': cron,
    'prompt': prompt,
    'enabled': enabled,
    'last_run': lastRun,
  };

  Routine copyWith({String? cron, String? prompt, bool? enabled}) => Routine(
    id: id,
    cron: cron ?? this.cron,
    prompt: prompt ?? this.prompt,
    enabled: enabled ?? this.enabled,
    lastRun: lastRun,
    invalid: invalid,
  );
}

/// [list] with [r] replacing the routine of the same id, or appended when new.
List<Routine> upsertRoutine(List<Routine> list, Routine r) =>
    list.any((x) => x.id == r.id)
    ? [for (final x in list) x.id == r.id ? r : x]
    : [...list, r];

List<Routine> removeRoutine(List<Routine> list, String id) => [
  for (final x in list)
    if (x.id != id) x,
];

/// Five whitespace-separated cron fields. A shape check to catch a typo before the call; hostd's
/// parser is the real validator and its error is shown when it refuses.
bool looksLikeCron(String s) {
  final parts = s.trim().split(RegExp(r'\s+'));
  return parts.length == 5 &&
      parts.every((p) => RegExp(r'^[0-9*/,\-A-Za-z?#LW]+$').hasMatch(p));
}
