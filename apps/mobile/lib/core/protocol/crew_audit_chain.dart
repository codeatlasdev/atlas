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
/// keeps: retention, or a log rewritten from just past the pin), `too_long` (more lines than a proof carries),
/// `key_changed` (another signing key than the first one seen) or `contradicted` (the crew log says the crewmate was
/// deleted while its log was still there: someone wrote that line).
const chainChangeStatuses = {
  'changed',
  'shorter',
  'aged_out',
  'too_long',
  'key_changed',
  'contradicted',
};

/// An id as hostd writes it: one plain path component.
final _validId = RegExp(r'^[A-Za-z0-9_-]{1,128}$');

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
    this.keyId,
    this.lineSeq,
    this.lineHash,
  });

  final String log;
  final int seq;

  /// The pinned hash (empty for `key_changed`).
  final String hash;
  final String status;

  /// The head the server reports now: what accepting would pin.
  final int? headSeq;
  final String? headHash;

  /// For `key_changed`: the key the server signs with now.
  final String? keyId;

  /// For `contradicted`: the deletion line of the crew log that is accepted. The row's [seq]/[hash] (and head) are
  /// the pin this phone holds of the crewmate's log: what the server records the acceptance against, never replaced.
  final int? lineSeq;
  final String? lineHash;

  /// When this phone saw the line (unix seconds).
  final int since;

  /// The first report of this change: the one that interrupts.
  final bool fresh;
}

/// A pin dropped because the crew log says the crewmate was deleted: a notice, not an alert (nothing to accept).
/// [unproven]: the deletion names a later line of the log than the pinned one, so lines this phone never checked went
/// with it.
class ChainNotice {
  const ChainNotice({
    required this.log,
    required this.unproven,
    required this.at,
  });

  final String log;
  final bool unproven;
  final int at;

  Map<String, dynamic> toJson() => {'log': log, 'unproven': unproven, 'at': at};

  static ChainNotice? fromJson(Object? j) {
    if (j is! Map) return null;
    final log = j['log'], at = j['at'];
    if (log is! String || at is! num) return null;
    return ChainNotice(
      log: log,
      unproven: j['unproven'] == true,
      at: at.toInt(),
    );
  }
}

/// The notices kept in preferences that are not older than a week.
List<ChainNotice> decodeNotices(String? text, int now) {
  if (text == null || text.isEmpty) return const [];
  try {
    final v = jsonDecode(text);
    if (v is! List) return const [];
    return [
      for (final j in v)
        if (ChainNotice.fromJson(j) case final n? when n.at > now - 7 * 86400)
          n,
    ];
  } on FormatException {
    return const [];
  }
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

/// What the accepted history keeps of an accepted [change]. A contradicted row is the deletion line that was accepted (its
/// pin may be none, seq 0): it says that line's seq.
AcceptedHistory acceptedEntry(ChainChange change, int now) => AcceptedHistory(
  log: change.log,
  seq: change.status == 'contradicted'
      ? change.lineSeq ?? change.seq
      : change.seq,
  at: now,
);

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

/// One step of checking a pin: decided ([status]), or good so far and the next page starts at [next].
class ProofStep {
  const ProofStep.done(String this.status) : next = null;
  const ProofStep.more(({int seq, String hash}) this.next) : status = null;

  final String? status;
  final ({int seq, String hash})? next;
}

/// The most pins one `crew_audit_head` answers (hostd's bound): a phone with more asks in batches.
const pinBatch = 64;

/// The most pages of a proof read for one pin in one sync (a page is at most 400 lines).
const _maxPages = 32;

/// The most bytes of proof read for one pin in one sync: past it the pin is `too_long`.
const _maxProofBytes = 8 * 1024 * 1024;

/// The most bytes of proof read in one read across all logs: the logs not done by then go to `more`.
const _maxSyncBytes = 32 * 1024 * 1024;

/// A page carries at most this many lines or bytes: a shorter one that says there is more is no progress.
const _pageLines = 400;
const _pageBytes = 256 * 1024;

/// A log in `more` this many reads running, or this long, or not catching up, is called behind.
const _behindAfterSyncs = 3;
const _behindAfterSecs = 86400;

/// What this phone decides from a page of a proof (mirrors `atlas_core::audit_chain::check_proof`): [lines] are the
/// raw lines of the log from the pinned [seq] onward; the pinned line must be there with the pinned hash, every next
/// line the next `seq` naming the hash of the one before it (never without that link after a chained line), and the
/// line at [headSeq] must be the head (lines after it are not looked at). A page the server says has more that is good
/// but stops short is [ProofStep.more]; one that gets nowhere is `too_long`.
ProofStep checkProof({
  required int seq,
  required String hash,
  required List<String> lines,
  required bool truncated,
  required int headSeq,
  required String headHash,
}) {
  if (lines.isEmpty) {
    return ProofStep.done(
      truncated
          ? 'too_long'
          : headSeq == seq && headHash == hash
          ? 'ok'
          : 'changed',
    );
  }
  if (_seqOf(lines.first) != seq || _sha256Hex(lines.first) != hash) {
    return const ProofStep.done('changed');
  }
  var at = seq;
  var prev = hash;
  var chained = _linkOf(lines.first) != null;
  for (final l in lines.skip(1)) {
    if (at >= headSeq) break;
    final (link, readable) = _linkOfChecked(l);
    if (!readable || _seqOf(l) != at + 1 || (link != null && link != prev)) {
      return const ProofStep.done('changed');
    }
    // A line with no link after one that has it: someone took the link off.
    if (link == null && chained) return const ProofStep.done('changed');
    chained = link != null;
    at += 1;
    prev = _sha256Hex(l);
  }
  if (at == headSeq) return ProofStep.done(prev == headHash ? 'ok' : 'changed');
  // Only a full page counts: a server that answers a few lines at a time, saying there is more, would keep a pin from
  // ever reaching the tail, so a short page is no progress.
  final full =
      lines.length >= _pageLines ||
      lines.fold<int>(0, (n, l) => n + l.length) >= _pageBytes;
  if (truncated && full && at > seq && at < headSeq) {
    return ProofStep.more((seq: at, hash: prev));
  }
  return ProofStep.done(truncated ? 'too_long' : 'changed');
}

String? _linkOf(String line) => _linkOfChecked(line).$1;

/// `prev_hash` of a line and whether the line reads at all.
(String?, bool) _linkOfChecked(String line) {
  try {
    final v = jsonDecode(line);
    final link = v is Map ? v['prev_hash'] : null;
    return (link is String ? link : null, true);
  } on FormatException {
    return (null, false);
  }
}

/// What this phone decides about one pin it sent (mirrors `atlas_core::audit_chain::judge_pin`): a pin the server left
/// out of its answer, or gave no head for, is `changed` (a server that wants a pin to vanish only has to leave it
/// out); `no_log` and `aged_out` come back as they are (see [deletedIn]), the rest comes from the lines.
ProofStep judgePin({
  required AuditPin pin,
  required String? server,
  required ({int seq, String hash})? head,
  required List<String> lines,
  required bool truncated,
}) {
  if (server == null) return const ProofStep.done('changed');
  if (server == 'no_log') return const ProofStep.done('no_log');
  if (head == null) return const ProofStep.done('changed');
  if (server == 'aged_out') return const ProofStep.done('aged_out');
  if (head.seq < pin.seq) return const ProofStep.done('shorter');
  return checkProof(
    seq: pin.seq,
    hash: pin.hash,
    lines: lines,
    truncated: truncated,
    headSeq: head.seq,
    headHash: head.hash,
  );
}

/// Whether the lines of the crew-wide log (checked against its pin, only up to the head: what comes after was never
/// proven) say crewmate [id] was deleted after the line [pin] names: the line carries the last line of that crewmate's
/// own log (`audit_head`), which must be the pinned line or a later one. Mirrors `atlas_core::audit_chain::deleted_in`.
bool deletedIn(List<String> lines, String id, AuditPin pin, int headSeq) =>
    deletionHead(lines, id, pin, headSeq) != null;

/// [deletedIn], and the `seq` of the last line of the crewmate's log that the deletion names (`audit_head`): when it is
/// later than the pinned line, lines this phone never checked went with the log.
int? deletionHead(List<String> lines, String id, AuditPin pin, int headSeq) {
  for (final l in lines) {
    try {
      final v = jsonDecode(l);
      if (v is! Map || v['kind'] != 'crewmate_deleted' || v['id'] != id) {
        continue;
      }
      final seq = v['seq'];
      if (seq is! int || seq > headSeq) continue;
      final head = v['audit_head'];
      final q = head is Map ? head['seq'] : null;
      if (q is! int) continue;
      if (q > pin.seq || (q == pin.seq && head['hash'] == pin.hash)) return q;
    } on FormatException {
      continue;
    }
  }
  return null;
}

/// The `crewmate_deleted` lines of [lines] numbered at or before [provenSeq]: the part of the crew log that was proven.
List<String> provenDeletions(List<String> lines, int provenSeq) => [
  for (final l in lines)
    if (_isProvenDeletion(l, provenSeq)) l,
];

bool _isProvenDeletion(String l, int provenSeq) {
  try {
    final v = jsonDecode(l);
    if (v is! Map || v['kind'] != 'crewmate_deleted') return false;
    final head = v['audit_head'];
    final seq = v['seq'];
    return head is Map && head['seq'] is int && seq is int && seq <= provenSeq;
  } on FormatException {
    return false;
  }
}

/// A log that is in `more` (proven part of the way): since when, for how many reads, and how far from its head.
class BehindRec {
  const BehindRec({
    required this.log,
    required this.since,
    required this.syncs,
    required this.gap,
  });

  final String log;
  final int since;
  final int syncs;
  final int gap;

  Map<String, dynamic> toJson() => {
    'log': log,
    'since': since,
    'syncs': syncs,
    'gap': gap,
  };

  static BehindRec? fromJson(Object? j) {
    if (j is! Map) return null;
    final log = j['log'],
        since = j['since'],
        syncs = j['syncs'],
        gap = j['gap'];
    if (log is! String || since is! num || syncs is! num || gap is! num) {
      return null;
    }
    return BehindRec(
      log: log,
      since: since.toInt(),
      syncs: syncs.toInt(),
      gap: gap.toInt(),
    );
  }
}

/// Mirrors `atlas_core::audit_chain::is_behind`.
bool isBehind(int syncs, int since, int now, int gap, int? prevGap) =>
    syncs >= _behindAfterSyncs ||
    now - since > _behindAfterSecs ||
    (syncs >= 2 && prevGap != null && gap >= prevGap);

/// The logs the judged pins left in `more`, with how long and for how many reads, and which of them are behind (the
/// banner). A log that is no longer in `more` has caught up and drops out.
({List<BehindRec> recs, List<({String log, int gap})> shown}) updateBehind(
  List<BehindRec> before,
  List<Map<String, dynamic>> judged,
  int now,
) {
  final recs = <BehindRec>[];
  final shown = <({String log, int gap})>[];
  for (final p in judged) {
    if (p['status'] != 'more' || p['gap'] is! int) continue;
    final log = p['log'] as String;
    final prior = before.where((b) => b.log == log).firstOrNull;
    final rec = BehindRec(
      log: log,
      since: prior?.since ?? now,
      syncs: (prior?.syncs ?? 0) + 1,
      gap: p['gap'] as int,
    );
    if (isBehind(rec.syncs, rec.since, now, rec.gap, prior?.gap)) {
      shown.add((log: log, gap: rec.gap));
    }
    recs.add(rec);
  }
  return (recs: recs, shown: shown);
}

/// The reply with the status of every pin in [pins] decided here and never taken from the server: one entry for each
/// pin sent (a missing answer is `changed`), the proof read page by page through [more] (the last line of a page is the
/// pin of the next), a `no_log` kept only for a crewmate the crew log says was deleted.
Future<Map<String, dynamic>> judgePins(
  Map<String, dynamic> reply,
  List<AuditPin> pins,
  Future<Map<String, dynamic>> Function(AuditPin next) more, [
  List<String> deletions = const [],
  List<ContradictedLine> accepted = const [],
  List<ContradictedLine> held = const [],
]) async {
  var spent = 0;
  Map<dynamic, dynamic>? entryOf(Map<String, dynamic> r, String log, int seq) {
    final checked = r['pins'];
    if (checked is! List) return null;
    for (final e in checked.whereType<Map>()) {
      if (e['log'] == log && e['seq'] == seq) return e;
    }
    return null;
  }

  final heads = reply['heads'];
  ({int seq, String hash})? headOf(String log) {
    if (heads is! List) return null;
    for (final h in heads.whereType<Map>()) {
      final seq = h['seq'], hash = h['hash'];
      if (h['log'] == log && seq is num && hash is String) {
        return (seq: seq.toInt(), hash: hash);
      }
    }
    return null;
  }

  (List<String>, bool) pageOf(Map<dynamic, dynamic>? e) {
    final proof = e?['proof'];
    if (proof is! Map) return (const <String>[], false);
    final lines = proof['lines'];
    return (
      [
        if (lines is List)
          for (final l in lines) '$l',
      ],
      proof['truncated'] == true,
    );
  }

  final decided = <Map<String, dynamic>>[];
  final read = <String, List<String>>{};
  final headSeqs = <String, int>{};
  for (final pin in pins) {
    final entry = entryOf(reply, pin.log, pin.seq);
    final server = entry?['status'] as String?;
    final head = headOf(pin.log);
    var (lines, truncated) = pageOf(entry);
    var at = pin;
    var status = 'too_long';
    ({int seq, String hash})? progress;
    final seen = <String>[];
    var bytes = 0;
    for (var page = 1; ; page++) {
      for (final l in lines) {
        bytes += l.length;
        spent += l.length;
      }
      // Only the crew log's lines are kept: they are what a deleted crewmate's `no_log` is checked against.
      if (pin.log == 'crew') seen.addAll(lines);
      final step = judgePin(
        pin: at,
        server: server,
        head: head,
        lines: lines,
        truncated: truncated,
      );
      if (step.status != null) {
        status = step.status!;
        break;
      }
      final next = step.next!;
      // One read covers a bounded part of a log; what was proven by then is kept as the pin, and the next read goes on
      // from it, so a long history is proven over a few reads and is never `too_long` for being long.
      if (page >= _maxPages ||
          bytes > _maxProofBytes ||
          spent > _maxSyncBytes) {
        status = 'more';
        progress = next;
        break;
      }
      at = AuditPin(log: pin.log, seq: next.seq, hash: next.hash, seen: 0);
      (lines, truncated) = pageOf(entryOf(await more(at), pin.log, next.seq));
    }
    read[pin.log] = seen;
    if (head != null) headSeqs[pin.log] = head.seq;
    decided.add({
      'log': pin.log,
      'seq': pin.seq,
      'status': status,
      if (progress != null)
        'next': {'seq': progress.seq, 'hash': progress.hash},
      if (progress != null && head != null)
        'gap': head.seq > progress.seq ? head.seq - progress.seq : 0,
    });
  }
  // A deletion line for a crewmate whose log is still there is false (or its id was reused): it is not kept, not used,
  // and it is said.
  final alive = <String>{
    for (final h in (heads is List ? heads : const []).whereType<Map>())
      if (h['log'] is String) h['log'] as String,
  };
  String? idOf(String l) {
    try {
      final v = jsonDecode(l);
      return v is Map && v['id'] is String ? v['id'] as String : null;
    } on FormatException {
      return null;
    }
  }

  bool isAlive(String l) {
    final id = idOf(l);
    return id != null && alive.contains('crewmate:$id');
  }

  // The lines the person accepted, and the ones already listed and waiting for them, are said once (the pinned crew line
  // is the first line of the next proof), and such a line must not answer a later `no_log` either: the crewmate's log
  // going is not a deletion because a line the person called false says so.
  final skip = {
    for (final a in [...accepted, ...held]) '${a.seq}:${a.hash}',
  };
  // The crew log, as far as it was proven (to its head, or to the line this read got to): what it says about deleted
  // crewmates is kept, so a deletion proven in one read still answers the `no_log` of a later one.
  final crew = decided.where((d) => d['log'] == 'crew').firstOrNull;
  int? provenTo;
  if (crew?['status'] == 'ok') {
    provenTo = headSeqs['crew'];
  } else if (crew?['status'] == 'more') {
    final next = crew?['next'];
    provenTo = next is Map ? next['seq'] as int? : null;
  }
  // The list holds [maxContradicted] lines: a log with more is proven only up to the line before the first that does not
  // fit, so the next read (after the person accepted the listed ones) lists the rest instead of losing them.
  var contradictedCut = false;
  if (crew != null && provenTo != null) {
    final dels = provenDeletions(read['crew'] ?? const [], provenTo).toSet();
    final listed = <String>{};
    var room = maxContradicted - held.length;
    if (room < 0) room = 0;
    ({int seq, String line})? last;
    for (final l in read['crew'] ?? const <String>[]) {
      final seq = _seqOf(l);
      if (seq == null || seq > provenTo!) continue;
      final id = idOf(l);
      if (dels.contains(l) &&
          id != null &&
          _validId.hasMatch(id) &&
          alive.contains('crewmate:$id')) {
        final key = '$seq:${_sha256Hex(l)}';
        if (!skip.contains(key) && !listed.contains(key)) {
          if (room == 0) {
            final crewPin = pins.where((p) => p.log == 'crew').firstOrNull;
            final at = last == null
                ? (seq: crewPin?.seq ?? 0, hash: crewPin?.hash ?? '')
                : (seq: last.seq, hash: _sha256Hex(last.line));
            crew['status'] = 'more';
            crew['next'] = {'seq': at.seq, 'hash': at.hash};
            final headSeq = headSeqs['crew'] ?? at.seq;
            crew['gap'] = headSeq > at.seq ? headSeq - at.seq : 0;
            provenTo = at.seq;
            contradictedCut = true;
            break;
          }
          room--;
          listed.add(key);
        }
      }
      if (last == null || seq > last.seq) last = (seq: seq, line: l);
    }
  }
  final provenNow = provenTo == null
      ? <String>[]
      : provenDeletions(read['crew'] ?? const [], provenTo);
  // One that cannot be listed (not an id hostd writes, no `seq`) still counts: it is `more`.
  final contradicted = <ContradictedLine>[];
  var contradictedMore = false;
  for (final l in provenNow.where(isAlive)) {
    final id = idOf(l)!, seq = _seqOf(l), hash = _sha256Hex(l);
    if (seq != null && skip.contains('$seq:$hash')) continue;
    if (seq == null || !_validId.hasMatch(id)) {
      contradictedMore = true;
    } else if (!contradicted.any((c) => c.seq == seq && c.hash == hash)) {
      contradicted.add(ContradictedLine(id: id, seq: seq, hash: hash));
    }
  }
  final known = [
    for (final l in [...deletions, ...provenNow])
      if (!isAlive(l))
        if (_seqOf(l) case final seq?
            when skip.contains('$seq:${_sha256Hex(l)}'))
          ...const <String>[]
        else
          l,
  ];
  for (final d in decided) {
    if (d['status'] != 'no_log') continue;
    final log = d['log'] as String;
    final id = log.startsWith('crewmate:')
        ? log.substring('crewmate:'.length)
        : null;
    final pin = pins.where((p) => p.log == log && p.seq == d['seq']);
    final named = id != null && pin.isNotEmpty && provenTo != null
        ? deletionHead(known, id, pin.first, 1 << 53)
        : null;
    if (named != null) {
      d['unproven'] = named != pin.first.seq;
    } else {
      // Not in the part proven so far, and the crew log has more: this decision waits for a later read.
      d['status'] = crew?['status'] == 'more' ? 'more' : 'changed';
    }
  }
  // What stays kept: the lines that have not matched (a match tombstones the log: the line is spent) and whose
  // crewmate's log has not been seen again.
  final matched = {
    for (final d in decided)
      if (d['status'] == 'no_log')
        (d['log'] as String).substring('crewmate:'.length),
  };
  final keep = <String>[];
  for (final l in known) {
    final id = idOf(l);
    if (id != null && !matched.contains(id) && !keep.contains(l)) keep.add(l);
  }
  return {
    'heads': heads,
    'pins': decided,
    'keep': keep,
    'contradicted': contradicted,
    'contradictedMore': contradictedMore,
    'contradictedCut': contradictedCut,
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

/// What one read keeps and returns once its pins are judged ([judged], from [judgePins]): the preferences are named by
/// what they hold (`pins`, `deletions`, `behind`, `behind-shown`, `gone`, `notices`, `contradicted`,
/// `contradicted-more`, `key`, `key-alerted`) and reached through [read] and [write].
///
/// The contradiction list is written first: the crew pin moves past the line that raised the alert only after it, so a
/// write that fails leaves every pin where it was and the line is proven again by the next read. It never skips the
/// signing key: a changed key is still a change when that write failed.
Future<List<ChainChange>> settleRead({
  required Map<String, dynamic> judged,
  required Map<String, dynamic> reply,
  required List<AuditPin> held,
  required int now,
  required List<ContradictedRec> heldLies,
  required Future<String?> Function(String name) read,
  required Future<void> Function(String name, String value) write,
}) async {
  final goneBefore = [for (final g in jsonDecodeList(await read('gone'))) '$g'];
  final r = applyHead(judged, held, now, goneBefore);
  // A deletion the crew log claims for a crewmate whose log is still there: an alert like a changed pin, kept until the
  // person accepts it, against the pin this phone holds of that crewmate's log.
  final heldMore = await read('contradicted-more') == '1';
  final lies = contradictedChanges(
    heldLies,
    [for (final c in judged['contradicted'] as List) c as ContradictedLine],
    r.pins,
    now,
    foundMore:
        judged['contradictedMore'] == true || judged['contradictedCut'] == true,
    heldMore: heldMore,
  );
  final kept = await keepContradictions(
    write,
    listKey: 'contradicted',
    moreKey: 'contradicted-more',
    kept: lies.kept,
    more: !heldMore && judged['contradictedMore'] == true,
  );
  if (kept) {
    // What the crew log proved about deleted crewmates is kept for the read that finds their logs gone; and which logs
    // stay short of their head, for how long (the banner: nothing to accept, it clears when they catch up).
    final deletions = [for (final d in judged['keep'] as List) '$d'];
    await write(
      'deletions',
      jsonEncode(
        deletions
            .skip(deletions.length > 200 ? deletions.length - 200 : 0)
            .toList(),
      ),
    );
    final behind = updateBehind(
      [
        for (final b in jsonDecodeList(await read('behind')))
          ?BehindRec.fromJson(b),
      ],
      [
        for (final p in judged['pins'] as List)
          (p as Map).cast<String, dynamic>(),
      ],
      now,
    );
    await write(
      'behind',
      jsonEncode([for (final b in behind.recs) b.toJson()]),
    );
    await write(
      'behind-shown',
      jsonEncode([
        for (final b in behind.shown) {'log': b.log, 'gap': b.gap},
      ]),
    );
    await write('pins', encodePins(r.pins));
    await write('gone', jsonEncode(r.gone));
    if (r.notices.isNotEmpty) {
      final before = decodeNotices(await read('notices'), now);
      final all = <ChainNotice>[];
      for (final n in [...r.notices, ...before]) {
        if (!all.any((x) => x.log == n.log)) all.add(n);
      }
      await write(
        'notices',
        jsonEncode([for (final n in all.take(20)) n.toJson()]),
      );
    }
  }
  // The signing key is pinned too: another key is a change of its own.
  final keyId = headKeyId(reply);
  final state = keyState(await read('key'), keyId);
  if (state == 'first') await write('key', keyId!);
  final changes = [...r.changes, ...lies.changes];
  if (state != 'changed') return changes;
  final fresh = await read('key-alerted') != keyId;
  await write('key-alerted', keyId!);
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
}

/// What accepting the contradictions in [done] leaves on this phone: the accepted lines FIRST, then the shortened list
/// (a write that fails between them leaves the line in the accepted ones, never in neither, where it could answer a
/// later `no_log`), and the overflow flag cleared when [overflow] was accepted and nothing is left listed.
Future<void> recordAcceptedContradictions({
  required List<ChainChange> done,
  required bool overflow,
  required Future<String?> Function(String name) read,
  required Future<void> Function(String name, String value) write,
  required Future<void> Function(String name) remove,
}) async {
  final lines = [
    for (final a in jsonDecodeList(await read('accepted-lines')))
      ?ContradictedLine.fromJson(a),
    for (final d in done)
      ContradictedLine(
        id: d.log.substring('crewmate:'.length),
        seq: d.lineSeq!,
        hash: d.lineHash!,
      ),
  ];
  await write(
    'accepted-lines',
    jsonEncode([
      for (final l in lines.skip(
        lines.length > maxAcceptedLines ? lines.length - maxAcceptedLines : 0,
      ))
        l.toJson(),
    ]),
  );
  final left = [
    for (final c in jsonDecodeList(await read('contradicted')))
      if (ContradictedRec.fromJsonRec(c) case final r?)
        if (!done.any(
          (d) =>
              d.lineSeq == r.seq &&
              d.lineHash == r.hash &&
              d.log == 'crewmate:${r.id}',
        ))
          r,
  ];
  await write('contradicted', jsonEncode([for (final r in left) r.toJson()]));
  // The overflow row clears when every listed line is accepted: the ones that did not fit are accepted with them.
  if (overflow && left.isEmpty) await remove('contradicted-more');
}

/// The `crew_audit_head` arguments: the head of every log (`all`, so every log is pinned on every read) with the first
/// batch of pins; the next batches ask for the heads of the logs they carry.
Map<String, dynamic> headArgs(List<AuditPin> batch, {required bool first}) => {
  if (first) 'all': true else 'logs': {for (final p in batch) p.log}.toList(),
  'pins': [
    for (final p in batch) {'log': p.log, 'seq': p.seq, 'hash': p.hash},
  ],
};

/// The heads and the pin answers of every batch of [held] asked through [call] (a `crew_audit_head`): one reply for
/// [judgePins] and [applyHead]. The first reply to name a log's head wins; every pin of every batch is judged against
/// that one head, so a head is pinned only when the same read proved the pin against it.
Future<Map<String, dynamic>> askHeads(
  List<AuditPin> held,
  Future<Map<String, dynamic>> Function(Map<String, dynamic> args) call,
) async {
  final heads = <Map<dynamic, dynamic>>[];
  final answered = <dynamic>[];
  for (var i = 0; i == 0 || i < held.length; i += pinBatch) {
    final batch = held.skip(i).take(pinBatch).toList();
    final r = await call(headArgs(batch, first: i == 0));
    for (final h in (r['heads'] as List? ?? const []).whereType<Map>()) {
      if (!heads.any((x) => x['log'] == h['log'])) heads.add(h);
    }
    answered.addAll(r['pins'] as List? ?? const []);
  }
  return {'heads': heads, 'pins': answered};
}

/// Fold a `crew_audit_head` reply, judged by [judgePins], into the pins: a failed pin stays (and is reported), the others move to the new head,
/// and a log the server no longer has loses its pin.
({
  List<AuditPin> pins,
  List<ChainChange> changes,
  List<String> gone,
  List<ChainNotice> notices,
})
applyHead(
  Map<String, dynamic> reply,
  List<AuditPin> pins,
  int now, [
  List<String> goneBefore = const [],
]) {
  final heads = reply['heads'], checked = reply['pins'];
  if (heads is! List || checked is! List) {
    return (pins: pins, changes: const [], gone: goneBefore, notices: const []);
  }
  final changes = <ChainChange>[];
  final failed = <String>{};
  final gone = <(String, int)>{};
  // Logs proven part of the way (or waiting on another log): their head is not pinned yet.
  final waiting = <String>{};
  final progress = <(String, int), ({int seq, String hash})>{};
  final notices = <ChainNotice>[];
  for (final p in checked.whereType<Map>()) {
    final log = p['log'], seq = p['seq'], status = p['status'];
    if (log is! String || seq is! num) continue;
    if (status == 'more') {
      waiting.add(log);
      final n = p['next'];
      if (n is Map && n['seq'] is num && n['hash'] is String) {
        progress[(log, seq.toInt())] = (
          seq: (n['seq'] as num).toInt(),
          hash: n['hash'] as String,
        );
      }
    }
    if (status == 'no_log') {
      gone.add((log, seq.toInt()));
      notices.add(
        ChainNotice(log: log, unproven: p['unproven'] == true, at: now),
      );
    }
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
        // What this phone proved of a long history is the pin from now on.
        if (progress[(p.log, p.seq)] case final prog?)
          AuditPin(log: p.log, seq: prog.seq, hash: prog.hash, seen: p.seen)
        else if (changes.any(
          (c) => c.log == p.log && c.seq == p.seq && c.fresh,
        ))
          p.alert()
        else
          p,
  ];
  // Logs whose crewmate the crew log said was deleted: the tombstones. One that has a head again is a change, not a new
  // log to pin: a deletion is not a way to get a rewritten log pinned without a word.
  final tombstones = {...goneBefore, for (final g in gone) g.$1};
  for (final h in heads.whereType<Map>()) {
    final log = h['log'], seq = h['seq'], hash = h['hash'];
    if (log is! String || seq is! num || hash is! String) continue;
    if (!tombstones.contains(log)) continue;
    failed.add(log);
    changes.add(
      ChainChange(
        log: log,
        seq: 0,
        hash: '',
        status: 'changed',
        headSeq: seq.toInt(),
        headHash: hash,
        since: now,
        fresh: _alertedGone.add(log),
      ),
    );
  }
  for (final h in heads.whereType<Map>()) {
    final log = h['log'], seq = h['seq'], hash = h['hash'];
    if (log is! String || seq is! num || hash is! String) continue;
    if (failed.contains(log) || waiting.contains(log)) continue;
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
  return (
    pins: next,
    changes: changes,
    gone: tombstones.toList(),
    notices: notices,
  );
}

/// Tombstoned logs this session already told the person about.
final _alertedGone = <String>{};

/// A `crewmate_deleted` line of the crew log (its `seq` and the SHA-256 of the line) for a crewmate whose log is still
/// there.
class ContradictedLine {
  const ContradictedLine({
    required this.id,
    required this.seq,
    required this.hash,
  });

  final String id;
  final int seq;
  final String hash;

  Map<String, dynamic> toJson() => {'id': id, 'seq': seq, 'hash': hash};

  static ContradictedLine? fromJson(Object? j) {
    if (j is! Map) return null;
    final id = j['id'], seq = j['seq'], hash = j['hash'];
    if (id is! String || !_validId.hasMatch(id)) return null;
    if (seq is! num || hash is! String) return null;
    return ContradictedLine(id: id, seq: seq.toInt(), hash: hash);
  }
}

/// A contradiction kept, since when. The planted line is proven in one read only (the next ones start past it), so this
/// is what keeps the alert until the person accepts it.
class ContradictedRec extends ContradictedLine {
  const ContradictedRec({
    required super.id,
    required super.seq,
    required super.hash,
    required this.since,
  });

  final int since;

  @override
  Map<String, dynamic> toJson() => {...super.toJson(), 'since': since};

  static ContradictedRec? fromJsonRec(Object? j) {
    final line = ContradictedLine.fromJson(j);
    final since = j is Map ? j['since'] : null;
    if (line == null || since is! num) return null;
    return ContradictedRec(
      id: line.id,
      seq: line.seq,
      hash: line.hash,
      since: since.toInt(),
    );
  }
}

/// The most contradictions kept, and the most accepted lines remembered.
const maxContradicted = 100;
const maxAcceptedLines = 200;

/// The alerts of the deletion lines the crew log claims falsely: those kept from earlier reads and those [found] now,
/// each against the pin this phone holds of the crewmate's log ([pins]), which is what accepting records and never
/// replaces. The list is at most [maxContradicted] long ([judgePins] proves the crew log no further than that); [more] (a
/// line that cannot be listed, or more lines waiting behind the listed ones) is a row of its own. They stay until the
/// person accepts them.
({List<ContradictedRec> kept, bool more, List<ChainChange> changes})
contradictedChanges(
  List<ContradictedRec> held,
  List<ContradictedLine> found,
  List<AuditPin> pins,
  int now, {
  bool foundMore = false,
  bool heldMore = false,
}) {
  final kept = [
    ...held,
    for (final f in found)
      if (!held.any((h) => h.seq == f.seq && h.hash == f.hash))
        ContradictedRec(id: f.id, seq: f.seq, hash: f.hash, since: now),
  ];
  final more = heldMore || foundMore;
  final changes = <ChainChange>[];
  for (final r in kept) {
    final log = 'crewmate:${r.id}';
    final pin = pins.where((p) => p.log == log).firstOrNull;
    changes.add(
      ChainChange(
        log: log,
        seq: pin?.seq ?? 0,
        hash: pin?.hash ?? '',
        status: 'contradicted',
        headSeq: pin?.seq,
        headHash: pin?.hash,
        lineSeq: r.seq,
        lineHash: r.hash,
        since: r.since,
        fresh: _alertedLies.add('$log:${r.seq}:${r.hash}'),
      ),
    );
  }
  if (more) {
    changes.add(
      ChainChange(
        log: 'crew',
        seq: 0,
        hash: '',
        status: 'contradicted',
        since: now,
        fresh: _alertedLies.add('more'),
      ),
    );
  }
  return (kept: kept, more: more, changes: changes);
}

/// Crewmates whose false deletion line this session already told the person about.
final _alertedLies = <String>{};

/// Keep the contradiction list (and its overflow flag) through [write]. It is the first thing a read writes: the crew
/// pin moves past the line that raised the alert only after it, so a write that fails (`false`) leaves every pin where
/// it was and the line is proven again by the next read, never lost.
Future<bool> keepContradictions(
  Future<void> Function(String key, String value) write, {
  required String listKey,
  required String moreKey,
  required List<ContradictedRec> kept,
  required bool more,
}) async {
  try {
    await write(listKey, jsonEncode([for (final c in kept) c.toJson()]));
    if (more) await write(moreKey, '1');
    return true;
  } on Object {
    return false;
  }
}

/// The contradicted rows of [changes] accepted in ONE call (the server counts a call, not a line, against the accepts a
/// minute): the person confirmed the list once. [call] sends the arguments and answers the server's data (it throws on a refusal); the lines it
/// refuses (`refused: [{index, error}]`) are not in [done] and stay alerts, and a call that fails leaves every line one.
/// A row with no pin of that crewmate's log (it is gone, or was never pinned) goes by its line alone, with no pin: the
/// server records that only for a log it does not have and checks the exact deletion line either way, so a held line is
/// never stuck for good. The overflow row (no line) is not sent.
Future<({List<ChainChange> done, String? error})> acceptContradictions(
  List<ChainChange> changes,
  Future<Map<String, dynamic>> Function(Map<String, dynamic> args) call,
) async {
  final rows = [
    for (final c in changes)
      if (c.status == 'contradicted' && c.lineSeq != null) c,
  ];
  if (rows.isEmpty) return (done: const <ChainChange>[], error: null);
  try {
    final resp = await call({
      'reason': 'contradicted',
      'lines': [
        for (final c in rows)
          {
            'log': c.log,
            'seq': c.seq,
            'hash': c.hash.isEmpty ? '0' * 64 : c.hash,
            'line_seq': c.lineSeq,
            'line_hash': c.lineHash,
          },
      ],
    });
    final refused = {
      for (final r in (resp['refused'] as List? ?? const []).whereType<Map>())
        if (r['index'] is num) (r['index'] as num).toInt(): '${r['error']}',
    };
    return (
      done: [
        for (var i = 0; i < rows.length; i++)
          if (!refused.containsKey(i)) rows[i],
      ],
      error: refused.isEmpty ? null : refused.values.first,
    );
  } on Object catch (e) {
    return (done: const <ChainChange>[], error: '$e');
  }
}

/// The person accepted [changes]: the pin of each log becomes the head they were shown (not whatever the head is by
/// the next look: that one is proven from this one on the next read), and a log without a head to show loses its pin.
List<AuditPin> acceptHistory(
  List<AuditPin> pins,
  List<ChainChange> changes,
  int now,
) {
  // A contradicted deletion line is not a change of the crewmate's history: its pin is the one this phone proved and
  // stays as it is.
  final rows = [
    for (final c in changes)
      if (c.status != 'contradicted') c,
  ];
  final logs = {for (final c in rows) c.log};
  return [
    for (final p in pins)
      if (!logs.contains(p.log)) p,
    for (final c in rows)
      if (c.status != 'key_changed' && c.headSeq != null && c.headHash != null)
        AuditPin(log: c.log, seq: c.headSeq!, hash: c.headHash!, seen: now),
  ];
}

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
