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
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/crew_toolchain.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/crew_voice.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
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
    throw StateError(resp['error'] as String? ?? 'the server refused');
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
  CrewSettings settings,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crew_settings_set', settings.toArgs());
  if (resp['ok'] != true) {
    throw StateError(resp['error'] as String? ?? 'the server refused');
  }
  ref.invalidate(crewSettingsProvider(device));
  // Bypass off moves crewmates out of it: their rows are read again.
  ref.invalidate(crewProvider(device));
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
    throw StateError(resp['error'] as String? ?? 'the server refused');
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

/// Starts the sign-in terminal of [engine] on [device] (`crew_engine_login`, `Act` scope): the terminal runs only
/// that engine's login command, and the caller opens it (`TerminalScreen`, which keeps typing behind Face ID).
Future<EngineLogin> startEngineLogin(
  WidgetRef ref,
  MacDevice device,
  String engine,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crew_engine_login', {'engine': engine});
  if (resp['ok'] != true) {
    throw StateError(resp['error'] as String? ?? 'the server refused');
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
    throw StateError(resp['error'] as String? ?? 'the server refused');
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
String _pinsKey(MacDevice device) =>
    'audit-pins:${device.nodeId}|${device.crewServer ?? ''}';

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
      final heads = <Map<dynamic, dynamic>>[];
      final answered = <dynamic>[];
      for (var i = 0; i == 0 || i < held.length; i += pinBatch) {
        final batch = held.skip(i).take(pinBatch).toList();
        final r = await callCrew(
          ref,
          scope.device,
          'crew_audit_head',
          headArgs(batch, first: i == 0),
        );
        for (final h in (r['heads'] as List? ?? const []).whereType<Map>()) {
          if (!heads.any((x) => x['log'] == h['log'])) heads.add(h);
        }
        answered.addAll(r['pins'] as List? ?? const []);
      }
      final reply = {'heads': heads, 'pins': answered};
      final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
      final deletionsKey = _deletionsKey(scope.device);
      final deletions = [
        for (final d in jsonDecodeList(await prefs?.getString(deletionsKey)))
          '$d',
      ];
      final contradictedKey = _contradictedKey(scope.device);
      final moreKey = _contradictedMoreKey(scope.device);
      final heldLies = [
        for (final c in jsonDecodeList(await prefs?.getString(contradictedKey)))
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
      final goneKey = _goneKey(scope.device);
      final goneBefore = [
        for (final g in jsonDecodeList(await prefs?.getString(goneKey))) '$g',
      ];
      final r = applyHead(judged, held, now, goneBefore);
      // A deletion the crew log claims for a crewmate whose log is still there: an alert like a changed pin, kept until
      // the person accepts it, against the pin this phone holds of that crewmate's log.
      final heldMore = await prefs?.getString(moreKey) == '1';
      final lies = contradictedChanges(
        heldLies,
        [for (final c in judged['contradicted'] as List) c as ContradictedLine],
        r.pins,
        now,
        foundMore:
            judged['contradictedMore'] == true ||
            judged['contradictedCut'] == true,
        heldMore: heldMore,
      );
      // First: what keeps the alert is written before the crew pin moves past the line that raised it. A write that
      // fails leaves every pin where it was, so the line is proven again by the next read instead of being lost; this
      // read still shows it.
      if (prefs != null &&
          !await keepContradictions(
            prefs.setString,
            listKey: contradictedKey,
            moreKey: moreKey,
            kept: lies.kept,
            more: !heldMore && judged['contradictedMore'] == true,
          )) {
        return [...r.changes, ...lies.changes];
      }
      // What the crew log proved about deleted crewmates is kept for the read that finds their logs gone; and which
      // logs stay short of their head, for how long (the banner: nothing to accept, it clears when they catch up).
      final kept = [for (final d in judged['keep'] as List) '$d'];
      await prefs?.setString(
        deletionsKey,
        jsonEncode(
          kept.skip(kept.length > 200 ? kept.length - 200 : 0).toList(),
        ),
      );
      final behindKey = _behindKey(scope.device);
      final behind = updateBehind(
        [
          for (final b in jsonDecodeList(await prefs?.getString(behindKey)))
            ?BehindRec.fromJson(b),
        ],
        [
          for (final p in judged['pins'] as List)
            (p as Map).cast<String, dynamic>(),
        ],
        DateTime.now().millisecondsSinceEpoch ~/ 1000,
      );
      await prefs?.setString(
        behindKey,
        jsonEncode([for (final r in behind.recs) r.toJson()]),
      );
      await prefs?.setString(
        _behindShownKey(scope.device),
        jsonEncode([
          for (final b in behind.shown) {'log': b.log, 'gap': b.gap},
        ]),
      );
      await prefs?.setString(key, encodePins(r.pins));
      await prefs?.setString(goneKey, jsonEncode(r.gone));
      final newNotices = r.notices;
      if (newNotices.isNotEmpty) {
        final noticesKey = _noticesKey(scope.device);
        final before = decodeNotices(await prefs?.getString(noticesKey), now);
        final all = <ChainNotice>[];
        for (final n in [...newNotices, ...before]) {
          if (!all.any((x) => x.log == n.log)) all.add(n);
        }
        await prefs?.setString(
          noticesKey,
          jsonEncode([for (final n in all.take(20)) n.toJson()]),
        );
      }
      // The signing key is pinned too: another key is a change of its own.
      final keyId = headKeyId(reply);
      final stored = await prefs?.getString(_keyIdKey(scope.device));
      final state = keyState(stored, keyId);
      if (state == 'first') {
        await prefs?.setString(_keyIdKey(scope.device), keyId!);
      }
      final changes = [...r.changes, ...lies.changes];
      if (state != 'changed') return changes;
      final alertedKey = _keyAlertedKey(scope.device);
      final fresh = await prefs?.getString(alertedKey) != keyId;
      await prefs?.setString(alertedKey, keyId!);
      return [
        ...changes,
        ChainChange(
          log: 'key',
          seq: 0,
          hash: '',
          status: 'key_changed',
          keyId: keyId,
          since: now,
          fresh: fresh,
        ),
      ];
    });

String _deletionsKey(MacDevice device) =>
    'audit-deletions:${device.nodeId}|${device.crewServer ?? ''}';
String _behindKey(MacDevice device) =>
    'audit-behind:${device.nodeId}|${device.crewServer ?? ''}';
String _behindShownKey(MacDevice device) =>
    'audit-behind-shown:${device.nodeId}|${device.crewServer ?? ''}';
String _noticesKey(MacDevice device) =>
    'audit-notices:${device.nodeId}|${device.crewServer ?? ''}';
String _contradictedKey(MacDevice device) =>
    'audit-contradicted:${device.nodeId}|${device.crewServer ?? ''}';
String _contradictedMoreKey(MacDevice device) =>
    'audit-contradicted-more:${device.nodeId}|${device.crewServer ?? ''}';
String _acceptedLinesKey(MacDevice device) =>
    'audit-accepted-lines:${device.nodeId}|${device.crewServer ?? ''}';
String _goneKey(MacDevice device) =>
    'audit-gone:${device.nodeId}|${device.crewServer ?? ''}';
String _keyIdKey(MacDevice device) =>
    'audit-key:${device.nodeId}|${device.crewServer ?? ''}';
String _keyAlertedKey(MacDevice device) =>
    'audit-key-alerted:${device.nodeId}|${device.crewServer ?? ''}';
String _acceptedKey(MacDevice device) =>
    'audit-accepted:${device.nodeId}|${device.crewServer ?? ''}';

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
/// server refuses stays an alert and does not stop the others, a row with no pin to record it against is left as it is,
/// and the pins are never touched by it.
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
      throw StateError(resp['error'] as String? ?? 'the server refused');
    }
  }
  // The whole list in one call: the person confirmed it once (see [acceptContradictions]).
  final accepted = await acceptContradictions(changes, (args) async {
    final mux = await requireMuxOf(ref, scope.device);
    final resp = await mux.call('crew_audit_accept', args);
    if (resp['ok'] != true) {
      throw StateError(resp['error'] as String? ?? 'the server refused');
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
  if (done.isNotEmpty || overflow) {
    final contradictedKey = _contradictedKey(scope.device);
    final left = [
      for (final c in jsonDecodeList(await prefs?.getString(contradictedKey)))
        if (ContradictedRec.fromJsonRec(c) case final r?)
          if (!done.any(
            (d) =>
                d.lineSeq == r.seq &&
                d.lineHash == r.hash &&
                d.log == 'crewmate:${r.id}',
          ))
            r,
    ];
    await prefs?.setString(
      contradictedKey,
      jsonEncode([for (final r in left) r.toJson()]),
    );
    final linesKey = _acceptedLinesKey(scope.device);
    final lines = [
      for (final a in jsonDecodeList(await prefs?.getString(linesKey)))
        ?ContradictedLine.fromJson(a),
      for (final d in done)
        ContradictedLine(
          id: d.log.substring('crewmate:'.length),
          seq: d.lineSeq!,
          hash: d.lineHash!,
        ),
    ];
    await prefs?.setString(
      linesKey,
      jsonEncode([
        for (final l in lines.skip(
          lines.length > maxAcceptedLines ? lines.length - maxAcceptedLines : 0,
        ))
          l.toJson(),
      ]),
    );
    // The overflow row clears when every listed line is accepted: the ones that did not fit are accepted with them.
    if (overflow && left.isEmpty) {
      await prefs?.remove(_contradictedMoreKey(scope.device));
    }
  }
  if (history.any((c) => c.status == 'key_changed')) {
    await prefs?.remove(_keyIdKey(scope.device));
  }
  final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
  await prefs?.setString(
    _acceptedKey(scope.device),
    encodeAccepted([
      for (final c in [...history, ...done])
        AcceptedHistory(log: c.log, seq: c.seq, at: now),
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

/// A JSON list from preferences, empty when there is none or it does not read.
List<dynamic> jsonDecodeList(String? text) {
  if (text == null || text.isEmpty) return const [];
  try {
    final v = jsonDecode(text);
    return v is List ? v : const [];
  } on FormatException {
    return const [];
  }
}
