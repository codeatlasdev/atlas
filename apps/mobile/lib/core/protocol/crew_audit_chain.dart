/// The audit's hash chain as the phone shows it (R14, #711): the `crew_audit_head` and `crew_audit_verify` replies and
/// the owner-side pins, kept pure (no I/O) so a test reads hostd's own serialized replies.
///
/// Every time the phone reads an audit it asks for the head (`seq` and hash) of the log and gives back the heads it
/// remembers; hostd answers with the raw lines from each remembered line to the head and this phone checks them itself
/// ([judgePins]): what the server says about a pin is never taken on trust. A log the server cut short or rewrote and
/// re-chained no longer holds a pinned line, which the chain alone cannot show. A pin that fails stays, so the warning
/// stays until the person accepts the new history.
library;

import 'dart:convert';

import 'package:crypto/crypto.dart';

/// `info.caps` entry of a crew server that has the commands.
const crewAuditChainCap = 'crew_audit_chain';

/// A head this phone saw: line [seq] of [log] had [hash]; [seen] is unix seconds.
class AuditPin {
  const AuditPin({
    required this.log,
    required this.seq,
    required this.hash,
    required this.seen,
    this.alerted = false,
  });

  final String log;
  final int seq;
  final String hash;
  final int seen;

  /// The person was told about a change of this pin once.
  final bool alerted;

  AuditPin alert() =>
      AuditPin(log: log, seq: seq, hash: hash, seen: seen, alerted: true);

  Map<String, dynamic> toJson() => {
    'log': log,
    'seq': seq,
    'hash': hash,
    'seen': seen,
    if (alerted) 'alerted': true,
  };

  static AuditPin? fromJson(Object? j) {
    if (j is! Map) return null;
    final log = j['log'], seq = j['seq'], hash = j['hash'], seen = j['seen'];
    if (log is! String || seq is! num || hash is! String || seen is! num) {
      return null;
    }
    return AuditPin(
      log: log,
      seq: seq.toInt(),
      hash: hash,
      seen: seen.toInt(),
      alerted: j['alerted'] == true,
    );
  }
}

List<AuditPin> decodePins(String? text) {
  if (text == null || text.isEmpty) return const [];
  try {
    final v = jsonDecode(text);
    if (v is! List) return const [];
    return [for (final p in v) ?AuditPin.fromJson(p)];
  } on FormatException {
    return const [];
  }
}

String encodePins(List<AuditPin> pins) =>
    jsonEncode([for (final p in pins) p.toJson()]);

/// Why a pin failed: `changed` (edited or re-chained), `shorter` (cut), `aged_out` (older than anything the server
/// keeps: retention, or a log rewritten from just past the pin), `too_long` (more lines than a proof carries) or
/// `key_changed` (another signing key than the first one seen).
const chainChangeStatuses = {
  'changed',
  'shorter',
  'aged_out',
  'too_long',
  'key_changed',
};

/// A log whose pinned line is not provably in the server's log any more.
class ChainChange {
  const ChainChange({
    required this.log,
    required this.seq,
    required this.hash,
    required this.status,
    required this.since,
    required this.fresh,
    this.headSeq,
    this.headHash,
  });

  final String log;
  final int seq;

  /// The pinned hash (empty for `key_changed`).
  final String hash;
  final String status;

  /// The head the server reports now: what accepting would pin.
  final int? headSeq;
  final String? headHash;

  /// When this phone saw the line (unix seconds).
  final int since;

  /// The first report of this change: the one that interrupts.
  final bool fresh;
}

/// A history the person accepted, kept on this phone next to the pins.
class AcceptedHistory {
  const AcceptedHistory({
    required this.log,
    required this.seq,
    required this.at,
  });

  final String log;
  final int seq;
  final int at;

  Map<String, dynamic> toJson() => {'log': log, 'seq': seq, 'at': at};

  static AcceptedHistory? fromJson(Object? j) {
    if (j is! Map) return null;
    final log = j['log'], seq = j['seq'], at = j['at'];
    if (log is! String || seq is! num || at is! num) return null;
    return AcceptedHistory(log: log, seq: seq.toInt(), at: at.toInt());
  }
}

List<AcceptedHistory> decodeAccepted(String? text) {
  if (text == null || text.isEmpty) return const [];
  try {
    final v = jsonDecode(text);
    if (v is! List) return const [];
    return [for (final p in v) ?AcceptedHistory.fromJson(p)];
  } on FormatException {
    return const [];
  }
}

String encodeAccepted(List<AcceptedHistory> items) =>
    jsonEncode([for (final p in items.take(50)) p.toJson()]);

String _sha256Hex(String line) => sha256.convert(utf8.encode(line)).toString();

int? _seqOf(String line) {
  try {
    final v = jsonDecode(line);
    final s = v is Map ? v['seq'] : null;
    return s is int ? s : null;
  } on FormatException {
    return null;
  }
}

/// What this phone decides from a proof (mirrors `atlas_core::audit_chain::check_proof`): [lines] are the raw lines of
/// the log from the pinned [seq] to the head; the pinned line must be there with the pinned hash, every next line the
/// next `seq` naming the hash of the one before it, and the last must be the head. Returns `ok`, `changed` or
/// `too_long`.
String checkProof({
  required int seq,
  required String hash,
  required List<String> lines,
  required bool truncated,
  required int headSeq,
  required String headHash,
}) {
  if (truncated) return 'too_long';
  if (lines.isEmpty) {
    return headSeq == seq && headHash == hash ? 'ok' : 'changed';
  }
  if (_seqOf(lines.first) != seq || _sha256Hex(lines.first) != hash) {
    return 'changed';
  }
  var at = seq;
  var prev = hash;
  for (final l in lines.skip(1)) {
    Object? link;
    try {
      final v = jsonDecode(l);
      link = v is Map ? v['prev_hash'] : null;
    } on FormatException {
      return 'changed';
    }
    if (_seqOf(l) != at + 1 || (link is String && link != prev)) {
      return 'changed';
    }
    at += 1;
    prev = _sha256Hex(l);
  }
  return at == headSeq && prev == headHash ? 'ok' : 'changed';
}

/// The reply with every pin's status decided here: `no_log` and `aged_out` are the server's to say (nothing to check),
/// the rest comes from the lines it returned. A server that answers `ok` without lines that prove it is `changed`.
Map<String, dynamic> judgePins(
  Map<String, dynamic> reply,
  List<AuditPin> pins,
) {
  final heads = reply['heads'], checked = reply['pins'];
  if (heads is! List || checked is! List) return reply;
  return {
    ...reply,
    'pins': [
      for (final p in checked.whereType<Map>())
        () {
          final log = p['log'], seq = p['seq'], status = p['status'];
          final head = heads.whereType<Map>().where((h) => h['log'] == log);
          final held = pins.where((x) => x.log == log && x.seq == seq);
          if (log is! String ||
              seq is! num ||
              status == 'no_log' ||
              status == 'aged_out' ||
              head.isEmpty ||
              held.isEmpty) {
            return p;
          }
          final hs = head.first['seq'], hh = head.first['hash'];
          if (hs is! num || hh is! String) return p;
          if (hs < seq) return {...p, 'status': 'shorter'};
          final proof = p['proof'];
          final lines = proof is Map && proof['lines'] is List
              ? [for (final l in proof['lines'] as List) '$l']
              : <String>[];
          return {
            ...p,
            'status': checkProof(
              seq: seq.toInt(),
              hash: held.first.hash,
              lines: lines,
              truncated: proof is Map && proof['truncated'] == true,
              headSeq: hs.toInt(),
              headHash: hh,
            ),
          };
        }(),
    ],
  };
}

/// The signing key against the one first seen on this server: `none`, `first`, `same` or `changed`.
String keyState(String? stored, String? keyId) {
  if (keyId == null || keyId.isEmpty) return 'none';
  if (stored == null || stored.isEmpty) return 'first';
  return stored == keyId ? 'same' : 'changed';
}

/// The signing key id of a `crew_audit_head` reply, if it carries one.
String? headKeyId(Map<String, dynamic> reply) {
  final heads = reply['heads'];
  if (heads is! List) return null;
  for (final h in heads.whereType<Map>()) {
    if (h['key_id'] is String) return h['key_id'] as String;
  }
  return null;
}

/// The `crew_audit_head` arguments: the logs to take the head of, and every pin held for them.
Map<String, dynamic> headArgs(List<String> logs, List<AuditPin> pins) => {
  'logs': logs,
  'pins': [
    for (final p in pins)
      if (logs.contains(p.log)) {'log': p.log, 'seq': p.seq, 'hash': p.hash},
  ],
};

/// Fold a `crew_audit_head` reply, judged by [judgePins], into the pins: a failed pin stays (and is reported), the others move to the new head,
/// and a log the server no longer has loses its pin.
({List<AuditPin> pins, List<ChainChange> changes}) applyHead(
  Map<String, dynamic> reply,
  List<AuditPin> pins,
  int now,
) {
  final heads = reply['heads'], checked = reply['pins'];
  if (heads is! List || checked is! List) {
    return (pins: pins, changes: const []);
  }
  final changes = <ChainChange>[];
  final failed = <String>{};
  final gone = <(String, int)>{};
  for (final p in checked.whereType<Map>()) {
    final log = p['log'], seq = p['seq'], status = p['status'];
    if (log is! String || seq is! num) continue;
    if (status == 'no_log') gone.add((log, seq.toInt()));
    if (!chainChangeStatuses.contains(status)) continue;
    final pin = pins.where((x) => x.log == log && x.seq == seq.toInt());
    final head = heads.whereType<Map>().where((h) => h['log'] == log);
    failed.add(log);
    changes.add(
      ChainChange(
        log: log,
        seq: seq.toInt(),
        hash: pin.isEmpty ? '' : pin.first.hash,
        status: status as String,
        headSeq: head.isEmpty ? null : (head.first['seq'] as num?)?.toInt(),
        headHash: head.isEmpty ? null : head.first['hash'] as String?,
        since: pin.isEmpty ? now : pin.first.seen,
        fresh: pin.isEmpty || !pin.first.alerted,
      ),
    );
  }
  var next = [
    for (final p in pins)
      if (!gone.contains((p.log, p.seq)))
        changes.any((c) => c.log == p.log && c.seq == p.seq && c.fresh)
            ? p.alert()
            : p,
  ];
  for (final h in heads.whereType<Map>()) {
    final log = h['log'], seq = h['seq'], hash = h['hash'];
    if (log is! String || seq is! num || hash is! String) continue;
    if (failed.contains(log)) continue;
    final old = next.where((p) => p.log == log);
    if (old.isNotEmpty && old.first.seq == seq && old.first.hash == hash) {
      continue;
    }
    next = [
      for (final p in next)
        if (p.log != log) p,
      AuditPin(log: log, seq: seq.toInt(), hash: hash, seen: now),
    ];
  }
  return (pins: next, changes: changes);
}

/// The person accepted the new history: forget the pins of [logs]; the next read pins the current heads.
List<AuditPin> acceptHistory(List<AuditPin> pins, List<String> logs) => [
  for (final p in pins)
    if (!logs.contains(p.log)) p,
];

enum ChainStatus { ok, partial, broken, empty }

/// One log of a `crew_audit_verify` reply.
class ChainReport {
  const ChainReport({
    required this.log,
    required this.status,
    required this.lines,
    required this.completeFromStart,
    required this.firstBreak,
    required this.unchainedFrom,
    required this.unchainedTo,
  });

  final String log;
  final ChainStatus status;
  final int lines;
  final bool completeFromStart;

  /// The `seq` of the first failing pair.
  final int? firstBreak;

  /// The lines an older Atlas wrote that nothing seals (partial).
  final int? unchainedFrom;
  final int? unchainedTo;
}

/// The reports of a `crew_audit_verify` reply, and whether crewmates that run as the crew user can read the key.
({List<ChainReport> logs, bool keysExposed}) parseVerify(
  Map<String, dynamic> reply,
) {
  final out = <ChainReport>[];
  for (final row in (reply['logs'] as List? ?? const []).whereType<Map>()) {
    final r = row['report'];
    if (r is! Map || row['log'] is! String) continue;
    final status = switch (r['status']) {
      'ok' => ChainStatus.ok,
      'partial' => ChainStatus.partial,
      'broken' => ChainStatus.broken,
      'empty' => ChainStatus.empty,
      _ => null,
    };
    if (status == null) continue;
    final breaks = (r['breaks'] as List? ?? const []).whereType<Map>();
    final loose = (r['segments'] as List? ?? const []).whereType<Map>().where(
      (s) => s['kind'] == 'unchained' && s['sealed_by'] == null,
    );
    out.add(
      ChainReport(
        log: row['log'] as String,
        status: status,
        lines: (r['lines'] as num?)?.toInt() ?? 0,
        completeFromStart: r['complete_from_start'] == true,
        firstBreak: breaks.isEmpty
            ? null
            : (breaks.first['seq'] as num?)?.toInt(),
        unchainedFrom: loose.isEmpty
            ? null
            : (loose.first['from_seq'] as num?)?.toInt(),
        unchainedTo: loose.isEmpty
            ? null
            : (loose.first['to_seq'] as num?)?.toInt(),
      ),
    );
  }
  return (logs: out, keysExposed: reply['keys_exposed'] == true);
}
