// Contract (R14, #711): the phone's audit chain models read the REAL `crew_audit_verify` and `crew_audit_head`
// replies of hostd, written by its serializer, never by hand:
//   UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_audit_chain.dart';

Map<String, dynamic> _fixture() => jsonDecode(
  File('../../testdata/crew/crew_audit_chain.json').readAsStringSync(),
) as Map<String, dynamic>;

Map<String, dynamic> _answer(
  List<Map<String, dynamic>> heads,
  List<Map<String, dynamic>> pins,
) => {'heads': heads, 'pins': pins};

void main() {
  const now = 1800000000;
  final heads = [
    for (final h in (_fixture()['head'] as Map)['heads'] as List)
      (h as Map).cast<String, dynamic>(),
  ];

  test('the verify reply names the status of the log', () {
    final v = parseVerify(
      (_fixture()['verify'] as Map).cast<String, dynamic>(),
    );
    expect(v.logs, hasLength(1));
    expect(v.logs.first.status, ChainStatus.ok);
    expect(v.logs.first.completeFromStart, isTrue);
    expect(v.logs.first.firstBreak, isNull);
  });

  test('the first read pins every head and reports nothing', () {
    final r = applyHead(_answer(heads, const []), const [], now);
    expect(r.changes, isEmpty);
    expect(r.pins.map((p) => p.log).toSet(), {for (final h in heads) h['log']});
  });

  test(
    'a pin the server holds moves on; arguments carry only the logs asked',
    () {
      final first = applyHead(_answer(heads, const []), const [], now).pins;
      final args = headArgs(['crew'], first);
      expect(args['logs'], ['crew']);
      expect(
        (args['pins'] as List).every((p) => (p as Map)['log'] == 'crew'),
        isTrue,
      );
      final grown = [
        for (final h in heads)
          {...h, 'seq': (h['seq'] as int) + 2, 'hash': 'f' * 64},
      ];
      final ok = [
        for (final p in first) {'log': p.log, 'seq': p.seq, 'status': 'ok'},
      ];
      final r = applyHead(_answer(grown, ok), first, now + 60);
      expect(r.changes, isEmpty);
      expect(
        r.pins.firstWhere((p) => p.log == grown.first['log']).seq,
        grown.first['seq'],
      );
    },
  );

  // A log the server re-chained or cut is reported against the stored pin, notifies once and the warning stays.
  test('a changed or cut log is reported, fresh once, and keeps its pin until accepted', () {
    final pins = applyHead(_answer(heads, const []), const [], now).pins;
    final crew = pins.firstWhere((p) => p.log == 'crew');
    final rewritten = _answer(
      [
        for (final h in heads) {...h, 'hash': 'e' * 64},
      ],
      [
        for (final p in pins)
          {
            'log': p.log,
            'seq': p.seq,
            'status': p.log == 'crew' ? 'changed' : 'ok',
          },
      ],
    );
    final first = applyHead(rewritten, pins, now + 100);
    expect(first.changes, hasLength(1));
    expect(first.changes.first.log, 'crew');
    expect(first.changes.first.fresh, isTrue);
    expect(first.changes.first.since, now);
    expect(first.pins.firstWhere((p) => p.log == 'crew').hash, crew.hash);
    final second = applyHead(rewritten, first.pins, now + 200);
    expect(second.changes.first.fresh, isFalse);
    final cut = applyHead(
      _answer(heads, [
        {'log': 'crew', 'seq': crew.seq, 'status': 'shorter'},
      ]),
      first.pins,
      now + 300,
    );
    expect(cut.changes.first.status, 'shorter');
    final accepted = acceptHistory(first.pins, ['crew']);
    expect(accepted.any((p) => p.log == 'crew'), isFalse);
    final after = applyHead(
      _answer(rewritten['heads']! as List<Map<String, dynamic>>, const []),
      accepted,
      now + 400,
    );
    expect(after.changes, isEmpty);
    expect(after.pins.firstWhere((p) => p.log == 'crew').hash, 'e' * 64);
  });

  // M2: a pin is judged from the lines the server returned, never from the verdict it states.
  group('the proof is checked on this phone', () {
    final proof = jsonDecode(
      File('../../testdata/crew/crew_audit_proof.json').readAsStringSync(),
    ) as Map<String, dynamic>;
    final pin = proof['pin'] as Map;
    final head = proof['head'] as Map;
    final lines = [for (final l in proof['lines'] as List) '$l'];
    String check({
      List<String>? use,
      bool truncated = false,
      String? hash,
      String? headHash,
    }) => checkProof(
      seq: pin['seq'] as int,
      hash: hash ?? pin['hash'] as String,
      lines: use ?? lines,
      truncated: truncated,
      headSeq: head['seq'] as int,
      headHash: headHash ?? head['hash'] as String,
    );

    test('the real lines from the pin to the head prove it', () {
      expect(check(), 'ok');
    });

    test('an edited, dropped or re-chained line is a change', () {
      expect(
        check(
          use: [
            lines[0],
            lines[1].replaceFirst('"seq"', '"x":1,"seq"'),
            ...lines.skip(2),
          ],
        ),
        'changed',
      );
      expect(check(use: [lines[0], lines[2]]), 'changed');
      expect(check(hash: '0' * 64), 'changed');
      expect(check(headHash: '0' * 64), 'changed');
      expect(check(use: const []), 'changed');
    });

    test('more lines than a proof carries is not ok', () {
      expect(check(use: const [], truncated: true), 'too_long');
    });

    test(
      'judgePins replaces an ok that has no proof, keeps no_log and aged_out',
      () {
        final held = [
          AuditPin(
            log: pin['log'] as String,
            seq: pin['seq'] as int,
            hash: pin['hash'] as String,
            seen: now,
          ),
        ];
        final heads = [
          {'log': pin['log'], 'seq': head['seq'], 'hash': head['hash']},
        ];
        String ask(String status, Object? p) =>
            ((judgePins({
                              'heads': heads,
                              'pins': [
                                {
                                  'log': pin['log'],
                                  'seq': pin['seq'],
                                  'status': status,
                                  'proof': p,
                                },
                              ],
                            }, held)['pins']
                            as List)
                        .first
                    as Map)['status']
                as String;
        expect(ask('ok', {'lines': lines, 'truncated': false}), 'ok');
        expect(ask('ok', null), 'changed');
        expect(
          ask('ok', {'lines': lines.take(2).toList(), 'truncated': false}),
          'changed',
        );
        expect(ask('ok', {'lines': <String>[], 'truncated': true}), 'too_long');
        expect(ask('aged_out', null), 'aged_out');
        expect(ask('no_log', null), 'no_log');
      },
    );

    test('aged_out and too_long are reported and keep the pin', () {
      final pins = applyHead(_answer(heads, const []), const [], now).pins;
      final crew = pins.firstWhere((p) => p.log == 'crew');
      for (final status in ['aged_out', 'too_long']) {
        final r = applyHead(
          _answer(heads, [
            {'log': 'crew', 'seq': crew.seq, 'status': status},
          ]),
          pins,
          now + 1,
        );
        expect(r.changes.first.status, status);
        expect(r.changes.first.fresh, isTrue);
        expect(r.pins.firstWhere((p) => p.log == 'crew').hash, crew.hash);
      }
    });
  });

  test(
    'the signing key is pinned: another key is a change, no key is nothing',
    () {
      expect(keyState(null, null), 'none');
      expect(keyState(null, 'SHA256:a'), 'first');
      expect(keyState('SHA256:a', 'SHA256:a'), 'same');
      expect(keyState('SHA256:a', 'SHA256:b'), 'changed');
    },
  );

  test('pins round-trip through storage and damage is ignored', () {
    final pins = applyHead(_answer(heads, const []), const [], now).pins;
    expect(
      decodePins(encodePins(pins)).map((p) => p.hash),
      pins.map((p) => p.hash),
    );
    expect(decodePins('{not json'), isEmpty);
    expect(decodePins(null), isEmpty);
    expect(
      decodePins(
        jsonEncode([
          {'log': 'crew'},
        ]),
      ),
      isEmpty,
    );
  });
}
