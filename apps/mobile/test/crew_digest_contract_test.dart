import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_digest.dart';

// The value report (`crew_value`) and the digests made (`crew_digest_list`, #701) as hostd's own serializer writes
// them: the fixtures are produced by Rust (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::digest), never by
// hand; the desktop reads the same files. Ana's engine reports usage and a merged pull request; Bia runs her agent in
// a terminal and her approval file lost its oldest lines.
Map<String, dynamic> obj(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

Set<FigureKind> kinds(ValueReport r) => {for (final f in r.figures) f.kind};

void main() {
  test('a full report has a line for every section it holds', () {
    final r = ValueReport(obj('crew_value.json'));
    expect(
      kinds(r),
      containsAll([
        FigureKind.counts,
        FigureKind.failed,
        FigureKind.prs,
        FigureKind.gate,
        FigureKind.approvals,
        FigureKind.tokens,
        FigureKind.cost,
        FigureKind.waits,
      ]),
    );
    final counts = r.figures.firstWhere((f) => f.kind == FigureKind.counts).v;
    expect(counts, {'done': 2, 'quiet': 1, 'failed': 1, 'needs': 0});
    expect(r.pullRequests.single.state, 'merged');
  });

  test('a crewmate with no recorded usage has no tokens or cost line', () {
    final r = ValueReport(obj('crew_value_terminal.json'));
    expect(r.json.containsKey('spend'), isFalse);
    expect(kinds(r), isNot(contains(FigureKind.tokens)));
    expect(kinds(r), isNot(contains(FigureKind.cost)));
    expect(kinds(r), isNot(contains(FigureKind.prs)));
  });

  test('the cost says how many turns it covers', () {
    final r = ValueReport(obj('crew_value.json'));
    final cost = r.figures.firstWhere((f) => f.kind == FigureKind.cost).v;
    expect(cost, {'usd': '0.01', 'usd_turns': 1, 'turns': 1});
  });

  test(
    'a file that lost its oldest lines is named, and what is never claimed',
    () {
      final r = ValueReport(obj('crew_value.json'));
      expect(r.partials.single.source, 'approvals.jsonl');
      expect(r.notMeasured, containsAll(['time_saved', 'value_usd']));
    },
  );

  test('the digests made carry the report they sent', () {
    final made = parseDigests(obj('crew_digest_list.json'));
    expect(made.first.sent, isTrue);
    expect(kinds(made.first.report!), contains(FigureKind.counts));
  });

  test(
    'a reply of a newer server with keys this build does not know still reads',
    () {
      final j = obj('crew_value.json')..['something_new'] = {'x': 1};
      (j['tasks'] as Map<String, dynamic>)['also_new'] = 3;
      expect(ValueReport(j).figures, isNotEmpty);
      expect(
        parseDigests({
          'entries': [1, 'x', null],
        }),
        isEmpty,
      );
    },
  );
}
