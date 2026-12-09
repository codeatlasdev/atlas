/// The audit's hash chain as the phone shows it (R14, #711): the `crew_audit_head` and `crew_audit_verify` replies and
/// the owner-side pins, kept pure (no I/O) so a test reads hostd's own serialized replies.
///
/// Every time the phone reads an audit it asks for the head (`seq` and hash) of the log and gives back the heads it
/// remembers; hostd answers whether each remembered line is still in its log with the same hash. A log the server cut
/// short or rewrote and re-chained no longer holds a pinned line, which the chain alone cannot show. A pin that
/// fails stays, so the warning stays until the person accepts the new history.
library;

import 'dart:convert';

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
    return [
      for (final p in v)
        if (AuditPin.fromJson(p) case final pin?) pin,
    ];
  } on FormatException {
    return const [];
  }
}

String encodePins(List<AuditPin> pins) =>
    jsonEncode([for (final p in pins) p.toJson()]);

/// A log whose pinned line the server no longer holds.
class ChainChange {
  const ChainChange({
    required this.log,
    required this.seq,
    required this.shorter,
    required this.since,
    required this.fresh,
  });

  final String log;
  final int seq;

  /// The log now ends before the pinned line (`shorter`), or has another line there (`changed`).
  final bool shorter;

  /// When this phone saw the line (unix seconds).
  final int since;

  /// The first report of this change: the one that interrupts.
  final bool fresh;
}

/// The `crew_audit_head` arguments: the logs to take the head of, and every pin held for them.
Map<String, dynamic> headArgs(List<String> logs, List<AuditPin> pins) => {
  'logs': logs,
  'pins': [
    for (final p in pins)
      if (logs.contains(p.log)) {'log': p.log, 'seq': p.seq, 'hash': p.hash},
  ],
};

/// Fold a `crew_audit_head` reply into the pins: a failed pin stays (and is reported), the others move to the new head,
/// and a log the server no longer has loses its pin.
({List<AuditPin> pins, List<ChainChange> changes}) applyHead(
  Map<String, dynamic> reply,
  List<AuditPin> pins,
  int now,
) {
  final heads = reply['heads'], checked = reply['pins'];
  if (heads is! List || checked is! List)
    return (pins: pins, changes: const []);
  final changes = <ChainChange>[];
  final failed = <String>{};
  final gone = <(String, int)>{};
  for (final p in checked.whereType<Map>()) {
    final log = p['log'], seq = p['seq'], status = p['status'];
    if (log is! String || seq is! num) continue;
    if (status == 'no_log') gone.add((log, seq.toInt()));
    if (status != 'changed' && status != 'shorter') continue;
    final pin = pins.where((x) => x.log == log && x.seq == seq.toInt());
    failed.add(log);
    changes.add(
      ChainChange(
        log: log,
        seq: seq.toInt(),
        shorter: status == 'shorter',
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
