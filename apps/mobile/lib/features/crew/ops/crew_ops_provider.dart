/// The reads and writes behind the crew operations screens (audit, usage, engine limits, crew
/// settings, routines). Each call goes to the crew server of [MacDevice] (relayed through the Mac for a
/// crew server behind one) and throws with the server's own message when it refuses.
library;

import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_capabilities.dart';

import 'package:atlas_mobile/core/protocol/crew_audit_chain.dart';
import 'package:atlas_mobile/core/protocol/crew_channels.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/crew_toolchain.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/crew_voice.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart'
    show HostRefusal;
import 'package:atlas_mobile/core/protocol/reply_error.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// `cmd` on [device]'s connection; the `data` of the reply, or a [StateError] with the reason.
Future<Map<String, dynamic>> callCrew(
  Ref ref,
  MacDevice device,
  String cmd, [
  Map<String, dynamic> args = const {},
]) async {
  final mux = await requireMux(ref, device);
  final resp = await mux.call(cmd, args);
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  return (resp['data'] as Map?)?.cast<String, dynamic>() ?? const {};
}

/// How many entries one audit read asks for (hostd caps what it sends too).
const auditPageSize = 200;

/// Which log to read: one crewmate's, or the crew's own (`crewmateId` null).
typedef AuditScope = ({MacDevice device, String? crewmateId});

/// The audit of [AuditScope], newest first (`crewmate_audit` / `crew_audit`).
final auditProvider = FutureProvider.autoDispose
    .family<List<AuditEntry>, AuditScope>((ref, scope) async {
      final id = scope.crewmateId;
      final data = await callCrew(
        ref,
        scope.device,
        id == null ? 'crew_audit' : 'crewmate_audit',
        {'id': ?id, 'limit': auditPageSize},
      );
      return parseAudit(data);
    });

/// A crewmate's token usage records (`crewmate_usage`), all time (hostd keeps what it was sent).
final usageProvider = FutureProvider.autoDispose
    .family<List<UsageRecord>, ({MacDevice device, String crewmateId})>((
      ref,
      key,
    ) async {
      final data = await callCrew(ref, key.device, 'crewmate_usage', {
        'id': key.crewmateId,
        'since': 0,
      });
      return parseUsage(data);
    });

/// What the engine CLIs expose about their limits (`engine_limits`).
final engineLimitsProvider = FutureProvider.autoDispose
    .family<EngineLimits, MacDevice>((ref, device) async {
      return EngineLimits.fromJson(
        await callCrew(ref, device, 'engine_limits'),
      );
    });

/// The crew-wide settings of a crew server (`crew_settings_get`).
final crewSettingsProvider = FutureProvider.autoDispose
    .family<CrewSettings, MacDevice>((ref, device) async {
      return CrewSettings.fromJson(
        await callCrew(ref, device, 'crew_settings_get'),
      );
    });

/// Whether the crew allows dictation (`crew_voice_status.enabled`). Off when the server is an older hostd that has
/// no voice, refuses, or cannot be reached: the mic never shows on a guess.
final crewVoiceProvider = FutureProvider.autoDispose
    .family<CrewVoice, MacDevice>((ref, device) async {
      try {
        return CrewVoice.fromJson(
          await callCrew(ref, device, 'crew_voice_status'),
        );
      } on StateError {
        return CrewVoice.off;
      } on DeviceUnavailable {
        return CrewVoice.off;
      }
    });

/// The shared Rust toolchain of the crew server (`crew_toolchain_status`, `read` scope). Nothing is shown when the
/// server is an older hostd that has no such command, refuses, or cannot be reached.
final crewToolchainProvider = FutureProvider.autoDispose
    .family<CrewToolchain, MacDevice>((ref, device) async {
      try {
        return CrewToolchain.fromJson(
          await callCrew(ref, device, 'crew_toolchain_status'),
        );
      } on StateError {
        return CrewToolchain.unavailable;
      } on DeviceUnavailable {
        return CrewToolchain.unavailable;
      }
    });

/// Saves [settings] (`crew_settings_set`, `Act` scope) and re-reads them.
Future<void> saveCrewSettings(
  WidgetRef ref,
  MacDevice device,
  CrewSettings settings, {
  CrewSettings? was,
}) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crew_settings_set', settings.toArgs(was: was));
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  ref.invalidate(crewSettingsProvider(device));
  // Bypass off moves crewmates out of it: their rows are read again.
  ref.invalidate(crewProvider(device));
}

/// The crew's escalation of unanswered cards (`crew_policy_get`, crew scope, and the people it names). Null: none, or a
/// server that has no channels per person.
final escalationProvider = FutureProvider.autoDispose
    .family<Escalation?, MacDevice>((ref, device) async {
      if (!(await ref.watch(hostInfoProvider(device).future)).hasChannels) {
        return null;
      }
      final policy = await callCrew(ref, device, 'crew_policy_get', {
        'scope': 'crew',
      });
      // Every member may read the people (#1357); a server from before that refuses a member, and the phone then shows the wait without the order.
      final members = await callCrew(
        ref,
        device,
        'member_list',
      ).then<Map<String, dynamic>?>((m) => m, onError: (_) => null);
      return Escalation.fromReplies(policy, members);
    });

/// What the person at this phone hears and follows (`member_prefs`). Null on a server that has no channels per person.
final memberPrefsProvider = FutureProvider.autoDispose
    .family<MemberPrefs?, MacDevice>((ref, device) async {
      if (!(await ref.watch(hostInfoProvider(device).future)).hasChannels) {
        return null;
      }
      return MemberPrefs.fromJson(await callCrew(ref, device, 'member_prefs'));
    });

/// Stores the caller's own `notify` and/or `follows` (`member_prefs_set`, a member only) and reads them again.
Future<void> saveMemberPrefs(
  WidgetRef ref,
  MacDevice device, {
  Map<String, dynamic>? notify,
  List<String>? follows,
}) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('member_prefs_set', {
    // An empty `notify` goes back to the server's.
    if (notify != null) 'notify': notify.isEmpty ? null : notify,
    'follows': ?follows,
  });
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  ref.invalidate(memberPrefsProvider(device));
}

/// Follows or stops following [key] (`crewmate:<id>` or `task:<id>`): its end is told to this person's channels. A refusal
/// throws; a server with no channels per person, or the owner (who follows nothing), does nothing.
Future<void> toggleFollow(WidgetRef ref, MacDevice device, String key) async {
  final prefs = await ref.read(memberPrefsProvider(device).future);
  if (prefs == null || prefs.owner) return;
  await saveMemberPrefs(ref, device, follows: prefs.toggled(key));
}

/// The AG-UI endpoint of [device] (`crew_agui_get`, `Read`); null from a crew server that has none (older hostd).
final aguiProvider = FutureProvider.autoDispose
    .family<AguiEndpoint?, MacDevice>((ref, device) async {
      try {
        final data = await callCrew(ref, device, 'crew_agui_get');
        // A server with no AG-UI refuses the command (or a stand-in answers with nothing): no card.
        return data.containsKey('listener')
            ? AguiEndpoint.fromJson(data)
            : null;
      } on StateError {
        return null;
      }
    });

/// Revokes a token of the AG-UI endpoint (`crew_agui_token_revoke`, `Act` scope): its open streams end at once.
Future<void> revokeAguiToken(WidgetRef ref, MacDevice device, String id) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crew_agui_token_revoke', {'id': id});
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  ref.invalidate(aguiProvider(device));
}

/// A crewmate's remote AG-UI agent (`crew_agui_engine_get`, `Read`).
final aguiEngineProvider = FutureProvider.autoDispose
    .family<AguiEngine, ({MacDevice device, String crewmateId})>((
      ref,
      key,
    ) async {
      return AguiEngine.fromJson(
        await callCrew(ref, key.device, 'crew_agui_engine_get', {
          'id': key.crewmateId,
        }),
      );
    });

/// Whether each engine of [device] is signed in (`crew_engine_status` with `refresh`: hostd runs each engine's
/// own status command, bounded, so the row is the truth when the screen opens and after a sign-in).
final engineStatusProvider = FutureProvider.autoDispose
    .family<List<EngineStatus>, MacDevice>((ref, device) async {
      return parseEngineStatus(
        await callCrew(ref, device, 'crew_engine_status', {'refresh': true}),
      );
    });

/// The plan windows of [device]'s engine accounts (`crew_plan_usage`, #1267), read again when the server says one moved.
final planUsageProvider = FutureProvider.autoDispose
    .family<List<PlanReading>, MacDevice>((ref, device) async {
      ref.listen(devicePushEventsProvider(device), (_, ev) {
        if (ev.value?['ev'] == 'crew_plan_usage') ref.invalidateSelf();
      });
      try {
        return parsePlanUsage(
          await callCrew(ref, device, 'crew_plan_usage', {}),
        );
      } on StateError {
        // A server older than the command, or one that refuses it: nothing to show.
        return const [];
      } on DeviceUnavailable {
        return const [];
      }
    });

/// [engineStatusProvider] for one crewmate: where each crewmate runs as its own Linux user, an engine account is signed in per
/// crewmate, so the state the profile shows is that crewmate's (`crew_engine_status {crewmate}`). [crewmate] null: the server's.
typedef CrewmateEngineScope = ({MacDevice device, String? crewmate});
final crewmateEngineStatusProvider = FutureProvider.autoDispose
    .family<List<EngineStatus>, CrewmateEngineScope>((ref, scope) async {
      return parseEngineStatus(
        await callCrew(ref, scope.device, 'crew_engine_status', {
          'refresh': true,
          'crewmate': ?scope.crewmate,
        }),
      );
    });

/// Starts the sign-in terminal of [engine] on [device] (`crew_engine_login`, `Act` scope): the terminal runs only
/// that engine's login command, and the caller opens it (`TerminalScreen`, which keeps typing behind Face ID).
Future<EngineLogin> startEngineLogin(
  WidgetRef ref,
  MacDevice device,
  String engine, {
  String? account,
  String? crewmate,
}) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crew_engine_login', {
    'engine': engine,
    if (account != null && account != 'default') 'account': account,
    // Where each crewmate runs as its own Linux user, the sign-in is the crewmate's.
    'crewmate': ?crewmate,
  });
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  ref.invalidate(engineStatusProvider(device));
  return EngineLogin.fromJson((resp['data'] as Map).cast<String, dynamic>());
}

/// Replaces a crewmate's routines with [routines] (`crewmate_routine_set`, `Act` scope: hostd keeps the
/// whole list it is sent, and refuses the lot when one cron is invalid).
Future<void> saveRoutines(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  List<Routine> routines,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crewmate_routine_set', {
    'id': crewmateId,
    'routines': [for (final r in routines) r.toJson()],
  });
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  ref.invalidate(crewProvider(device));
}

/// What one crewmate has (`capability_list` for it): hostd's own tools and the registered external MCP servers, with
/// what decided each. `null` from a reply with no `effective`.
final capabilitiesProvider = FutureProvider.autoDispose
    .family<CrewmateCapabilities?, ({MacDevice device, String crewmateId})>((
      ref,
      key,
    ) async {
      final data = await callCrew(ref, key.device, 'capability_list', {
        'crewmate': key.crewmateId,
      });
      return CrewmateCapabilities.fromList(data);
    });

/// Where this phone keeps the heads it saw of [device]'s audit logs.
String _pinsKey(MacDevice device) => _auditKey(device, 'pins');

SharedPreferencesAsync? _prefs() {
  try {
    return SharedPreferencesAsync();
  } on StateError {
    return null; // no platform (tests): the pins are an extra, never a reason to fail a read
  }
}

/// The owner-side pins of the audit (R14): ask the server for the head of the crew log and of the crewmate's, give
/// back the heads this phone remembers, keep what it says. The changes are the logs whose pinned line the server no
/// longer holds: its history was cut or rewritten since this phone saw it.
final auditChainProvider = FutureProvider.autoDispose
    .family<List<ChainChange>, AuditScope>((ref, scope) async {
      final info = await ref.watch(hostInfoProvider(scope.device).future);
      if (!info.hasAuditChain) return const [];
      final prefs = _prefs();
      final key = _pinsKey(scope.device);
      final held = decodePins(await prefs?.getString(key));
      // Every log is pinned on every read; the pins go in batches of what hostd answers.
      final reply = await askHeads(
        held,
        (args) => callCrew(ref, scope.device, 'crew_audit_head', args),
      );
      final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
      final deletions = [
        for (final d in jsonDecodeList(
          await prefs?.getString(_deletionsKey(scope.device)),
        ))
          '$d',
      ];
      final heldLies = [
        for (final c in jsonDecodeList(
          await prefs?.getString(_contradictedKey(scope.device)),
        ))
          ?ContradictedRec.fromJsonRec(c),
      ];
      final judged = await judgePins(
        reply,
        held,
        (next) => callCrew(ref, scope.device, 'crew_audit_head', {
          'logs': [next.log],
          'pins': [
            {'log': next.log, 'seq': next.seq, 'hash': next.hash},
          ],
        }),
        deletions,
        [
          for (final a in jsonDecodeList(
            await prefs?.getString(_acceptedLinesKey(scope.device)),
          ))
            ?ContradictedLine.fromJson(a),
        ],
        heldLies,
      );
      return settleRead(
        judged: judged,
        reply: reply,
        held: held,
        now: now,
        heldLies: heldLies,
        read: (name) async => prefs?.getString(_auditKey(scope.device, name)),
        write: (name, value) async =>
            prefs?.setString(_auditKey(scope.device, name), value),
      );
    });

/// Where this phone keeps one thing of [device]'s audit pins (`pins`, `deletions`, `gone`, ...).
String _auditKey(MacDevice device, String name) =>
    'audit-$name:${device.nodeId}|${device.crewServer ?? ''}';

String _deletionsKey(MacDevice device) => _auditKey(device, 'deletions');
String _behindShownKey(MacDevice device) => _auditKey(device, 'behind-shown');
String _noticesKey(MacDevice device) => _auditKey(device, 'notices');
String _contradictedKey(MacDevice device) => _auditKey(device, 'contradicted');
String _acceptedLinesKey(MacDevice device) =>
    _auditKey(device, 'accepted-lines');
String _goneKey(MacDevice device) => _auditKey(device, 'gone');
String _keyIdKey(MacDevice device) => _auditKey(device, 'key');
String _acceptedKey(MacDevice device) => _auditKey(device, 'accepted');

/// The pins dropped by a deletion in the last week, newest first: said on the audit screen, nothing to accept.
final auditNoticesProvider = FutureProvider.autoDispose
    .family<List<ChainNotice>, AuditScope>((ref, scope) async {
      // Read again after every look at the pins (that is what writes them).
      await ref.watch(auditChainProvider(scope).future);
      final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
      return decodeNotices(
        await _prefs()?.getString(_noticesKey(scope.device)),
        now,
      );
    });

/// The logs the last read could not catch up on: said on the audit screen until they do, nothing to accept.
final auditBehindProvider = FutureProvider.autoDispose
    .family<List<({String log, int gap})>, AuditScope>((ref, scope) async {
      await ref.watch(auditChainProvider(scope).future);
      return [
        for (final b in jsonDecodeList(
          await _prefs()?.getString(_behindShownKey(scope.device)),
        ))
          if (b is Map && b['log'] is String && b['gap'] is num)
            (log: b['log'] as String, gap: (b['gap'] as num).toInt()),
      ];
    });

/// The histories the person accepted on this phone, newest first.
final auditAcceptedProvider = FutureProvider.autoDispose
    .family<List<AcceptedHistory>, AuditScope>((ref, scope) async {
      return decodeAccepted(
        await _prefs()?.getString(_acceptedKey(scope.device)),
      );
    });

/// The person confirmed a changed history: the server records who accepted it (`crew_audit_accept`; a server that
/// cannot is not accepted and the warning stays), then this phone forgets the failed pins (the next read pins the
/// current heads) and keeps what it accepted. A contradicted deletion line is recorded on its own, against the pin this
/// phone holds of that crewmate's log (old and new head alike), naming the line, the whole list in one call; a line the
/// server refuses stays an alert and does not stop the others, a row with no pin of that log (it is gone, or was never
/// pinned) goes by its line alone (the server records it only for a log it does not have), and the pins are never
/// touched by it.
Future<void> acceptAuditHistory(
  WidgetRef ref,
  AuditScope scope,
  List<ChainChange> changes,
) async {
  final history = [
    for (final c in changes)
      if (c.status != 'contradicted') c,
  ];
  for (final c in history) {
    final isKey = c.status == 'key_changed';
    if (!isKey && (c.headSeq == null || c.headHash == null)) continue;
    final mux = await requireMuxOf(ref, scope.device);
    final resp = await mux.call('crew_audit_accept', {
      if (isKey)
        'key_id': c.keyId
      else ...{
        'log': c.log,
        'seq': c.seq,
        'hash': c.hash.isEmpty ? '0' * 64 : c.hash,
        'new_seq': c.headSeq,
        'new_hash': c.headHash,
      },
    });
    if (resp['ok'] != true) {
      throw StateError(replyError(resp));
    }
  }
  // The whole list in one call: the person confirmed it once (see [acceptContradictions]).
  final accepted = await acceptContradictions(changes, (args) async {
    final mux = await requireMuxOf(ref, scope.device);
    final resp = await mux.call('crew_audit_accept', args);
    if (resp['ok'] != true) {
      throw StateError(replyError(resp));
    }
    return (resp['data'] as Map?)?.cast<String, dynamic>() ?? const {};
  });
  final done = accepted.done;
  final prefs = _prefs();
  final key = _pinsKey(scope.device);
  final held = decodePins(await prefs?.getString(key));
  await prefs?.setString(
    key,
    encodePins(
      acceptHistory(
        held,
        history,
        DateTime.now().millisecondsSinceEpoch ~/ 1000,
      ),
    ),
  );
  final goneKey = _goneKey(scope.device);
  await prefs?.setString(
    goneKey,
    jsonEncode([
      for (final g in jsonDecodeList(await prefs.getString(goneKey)))
        if (!history.any((c) => c.log == g)) g,
    ]),
  );
  final overflow = changes.any(
    (c) => c.status == 'contradicted' && c.lineSeq == null,
  );
  if (prefs != null && (done.isNotEmpty || overflow)) {
    await recordAcceptedContradictions(
      done: done,
      overflow: overflow,
      read: (name) => prefs.getString(_auditKey(scope.device, name)),
      write: (name, value) =>
          prefs.setString(_auditKey(scope.device, name), value),
      remove: (name) => prefs.remove(_auditKey(scope.device, name)),
    );
  }
  if (history.any((c) => c.status == 'key_changed')) {
    await prefs?.remove(_keyIdKey(scope.device));
  }
  final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
  await prefs?.setString(
    _acceptedKey(scope.device),
    encodeAccepted([
      for (final c in [...history, ...done]) acceptedEntry(c, now),
      ...decodeAccepted(await prefs.getString(_acceptedKey(scope.device))),
    ]),
  );
  ref.invalidate(auditChainProvider(scope));
  ref.invalidate(auditAcceptedProvider(scope));
  if (accepted.error != null) throw StateError(accepted.error!);
}

/// `crew_audit_verify` for [scope] (a crewmate's log, or every log with no id): read when the person asks.
final auditVerifyProvider = FutureProvider.autoDispose
    .family<({List<ChainReport> logs, bool keysExposed}), AuditScope>((
      ref,
      scope,
    ) async {
      final id = scope.crewmateId;
      return parseVerify(
        await callCrew(ref, scope.device, 'crew_audit_verify', {'id': ?id}),
      );
    });

/// Adds an engine account (`crew_engine_account_add`, `Act` scope): a subscription to sign in, or an API key the server
/// checks with the provider before it keeps it. Throws a [HostRefusal] when it is refused (a key the provider rejects,
/// an engine that takes one sign-in only). The key is not kept here.
Future<EngineAccount> addEngineAccount(
  WidgetRef ref,
  MacDevice device, {
  required String engine,
  required String label,
  String? apiKey,
}) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crew_engine_account_add', {
    'engine': engine,
    'label': label.trim(),
    if (apiKey != null && apiKey.trim().isNotEmpty) 'api_key': apiKey.trim(),
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(engineStatusProvider(device));
  return EngineAccount.fromJson(
    ((resp['data'] as Map)['account'] as Map).cast<String, dynamic>(),
  );
}

/// Signs an engine account out and forgets it (`crew_engine_account_remove`, `Act` scope).
Future<void> removeEngineAccount(
  WidgetRef ref,
  MacDevice device,
  String account,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crew_engine_account_remove', {
    'account': account,
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(engineStatusProvider(device));
  ref.invalidate(crewProvider(device));
}

/// Sets the engine accounts a crewmate runs on, in the order it tries them (`crewmate_update {engine: {accounts}}`; an empty
/// list: every account of the server). [engine] is the crewmate's engine as hostd lists it, so the rest of it is kept.
Future<void> setCrewmateAccounts(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  String engineKind,
  List<String> accounts,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crewmate_update', {
    'id': crewmateId,
    'engine': {'kind': engineKind, 'accounts': accounts},
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(crewProvider(device));
}
