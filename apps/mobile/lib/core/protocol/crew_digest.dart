/// The value report of a crew server (`crew_value`, hostd's `crew::digest`, #701) and the digests it made
/// (`crew_digest_list`) as the phone reads them. A figure the records do not hold is absent from the reply and gets
/// no line here: never a zero. Pure Dart: the contract tests feed it the fixtures hostd's own serializer wrote
/// (`test/fixtures/crew_value*.json`, `crew_digest_list.json`).
library;

/// The capability a crew server reports in `info.caps` when it answers `crew_value`.
const valueCap = 'crew_value';

/// One line of a report. [FigureKind] picks the sentence, [Figure.v] holds its numbers and words.
enum FigureKind {
  counts,
  cancelled,
  failed,
  needs,
  prs,
  gate,
  approvals,
  tokens,
  cost,
  elapsed,
  waits,
  skipped,
}

class Figure {
  const Figure(this.kind, this.v);
  final FigureKind kind;
  final Map<String, Object> v;
}

/// A record file that lost its oldest lines: which file, and the first moment (unix seconds) it still covers.
class Partial {
  const Partial(this.source, this.from);
  final String source;
  final int from;
}

class PullRequest {
  const PullRequest(this.url, this.state);
  final String url;

  /// `merged`, `closed`, `open` or `unknown` (not asked, or GitHub could not say).
  final String state;
}

int _i(Object? v) => (v as num?)?.toInt() ?? 0;

Map<String, dynamic>? _m(Object? v) => (v as Map?)?.cast<String, dynamic>();

/// `3h 05m`, `12m`, `45s`.
String duration(int s) {
  final h = s ~/ 3600;
  final m = s % 3600 ~/ 60;
  if (h > 0) return '${h}h ${m.toString().padLeft(2, '0')}m';
  return m > 0 ? '${m}m' : '${s}s';
}

String compactTokens(int n) {
  if (n >= 1000000) return '${(n / 1000000).toStringAsFixed(1)}M';
  return n >= 1000 ? '${(n / 1000).toStringAsFixed(1)}k' : '$n';
}

/// A report, read defensively: a key this build does not know is ignored, a missing section is a section the server
/// did not measure.
class ValueReport {
  ValueReport(this.json);

  final Map<String, dynamic> json;

  /// The span (unix seconds).
  int get from => _i(_m(json['window'])?['from']);
  int get until => _i(_m(json['window'])?['until']);

  /// The window was cut to the last 7 days (the server was off for longer).
  bool get capped => _m(json['window'])?['capped'] == true;

  /// What the report never claims (`time_saved`, `value_usd`, ...).
  List<String> get notMeasured => [
    for (final n in (json['not_measured'] as List?) ?? const []) '$n',
  ];

  List<PullRequest> get pullRequests => [
    for (final p in (_m(json['work'])?['prs_opened'] as List?) ?? const [])
      PullRequest(
        (p as Map)['url'] as String? ?? '',
        p['state'] as String? ?? 'unknown',
      ),
  ];

  List<Partial> get partials => [
    for (final b in (_m(json['basis'])?.values ?? const <dynamic>[]))
      if (_m(b)?['partial'] == true && _m(b)?['covered_from'] != null)
        Partial(_m(b)!['source'] as String? ?? '', _i(_m(b)!['covered_from'])),
  ];

  /// The lines this report holds a figure for, in the order the digest prints them.
  List<Figure> get figures {
    final out = <Figure>[];
    final t = _m(json['tasks']) ?? const <String, dynamic>{};
    final now = _m(_m(json['needs_you'])?['now']);
    out.add(
      Figure(FigureKind.counts, {
        'done': _i(t['done']),
        'quiet': _i(t['quiet']),
        'failed': _i(t['failed']),
        'needs': _i(now?['count']),
      }),
    );
    if (_i(t['cancelled']) > 0) {
      out.add(Figure(FigureKind.cancelled, {'n': _i(t['cancelled'])}));
    }
    final listed = (t['failed_list'] as List?)?.length ?? 0;
    if (listed > 0) {
      out.add(Figure(FigureKind.failed, {'n': listed + _i(t['failed_more'])}));
    }
    if (_i(now?['count']) > 0) {
      out.add(
        Figure(FigureKind.needs, {
          'n': _i(now!['count']),
          'age': duration(_i(now['oldest_age_s'])),
        }),
      );
    }
    final prs = pullRequests;
    if (prs.isNotEmpty) {
      int count(String s) => prs.where((p) => p.state == s).length;
      out.add(
        Figure(FigureKind.prs, {
          'n': prs.length,
          'merged': count('merged'),
          'closed': count('closed'),
          'open': count('open'),
          'unknown': count('unknown'),
        }),
      );
    }
    final gate = _m(_m(json['work'])?['gate']);
    if (gate != null) {
      out.add(
        Figure(FigureKind.gate, {
          'passed': _i(gate['passed']),
          'failed': _i(gate['failed']),
          'not_run': _i(gate['not_run']),
        }),
      );
    }
    final d = _m(_m(json['needs_you'])?['decided']);
    if (d != null) {
      out.add(
        Figure(FigureKind.approvals, {
          'person': _i(d['person']),
          'policy': _i(d['policy']),
          'system': _i(d['system']),
          'expired': _i(d['expired']),
        }),
      );
    }
    final s = _m(json['spend']);
    final tokens = _m(s?['tokens']);
    if (tokens != null &&
        (tokens['input'] != null || tokens['output'] != null)) {
      out.add(
        Figure(FigureKind.tokens, {
          'tokens': compactTokens(_i(tokens['input']) + _i(tokens['output'])),
        }),
      );
    }
    if (s?['usd'] != null) {
      out.add(
        Figure(FigureKind.cost, {
          'usd': (s!['usd'] as num).toStringAsFixed(2),
          'usd_turns': _i(s['usd_turns']),
          'turns': _i(s['turns']),
        }),
      );
    }
    final e = _m(json['elapsed']);
    if (e != null && _i(e['tasks']) > 0) {
      final w = _m(e['waits']);
      out.add(
        w == null
            ? Figure(FigureKind.elapsed, {
                'elapsed': duration(_i(e['sum_s'])),
                'n': _i(e['tasks']),
              })
            : Figure(FigureKind.waits, {
                'elapsed': duration(_i(e['sum_s'])),
                'n': _i(e['tasks']),
                'work': duration(_i(w['work_s'])),
                'waited': duration(_i(w['waited_s'])),
                'm': _i(w['tasks']),
              }),
      );
    }
    final k = _m(json['skipped']);
    if (k != null) {
      final by = (_m(k['by_reason'])?.values ?? const <dynamic>[]).fold<int>(
        0,
        (a, b) => a + _i(b),
      );
      out.add(
        Figure(FigureKind.skipped, {
          'skipped': by,
          'dropped': _i(k['dropped']),
          'stops': _i(k['budget_stops']),
        }),
      );
    }
    return out;
  }
}

/// A digest that was made (`crew_digest_list`): when its period ended, whether it was sent, and its report.
class DigestMade {
  DigestMade({
    required this.id,
    required this.until,
    required this.sent,
    this.reason,
    this.report,
  });

  final String id;
  final int until;
  final bool sent;
  final String? reason;
  final ValueReport? report;
}

/// The `entries` of a `crew_digest_list` reply; an entry that is not an object is left out.
List<DigestMade> parseDigests(Object? data) => [
  for (final e in (_m(data)?['entries'] as List?) ?? const [])
    if (e is Map)
      DigestMade(
        id: e['id'] as String? ?? '',
        until: _i(e['until']),
        sent: e['sent'] == true,
        reason: e['reason'] as String?,
        report: e['report'] is Map
            ? ValueReport((e['report'] as Map).cast<String, dynamic>())
            : null,
      ),
];
