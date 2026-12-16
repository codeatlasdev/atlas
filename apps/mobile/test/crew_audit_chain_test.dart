// Contract (R14, #711): the phone's audit chain models read the REAL `crew_audit_verify` and `crew_audit_head`
// replies of hostd, written by its serializer, never by hand:
//   UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain
import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_audit_chain.dart';

Map<String, dynamic> _fixture() => jsonDecode(
  File('../../testdata/crew/crew_audit_chain.json').readAsStringSync(),
) as Map<String, dynamic>;

Map<String, dynamic> _answer(
  List<Map<String, dynamic>> heads,
  List<Map<String, dynamic>> pins,
) => {'heads': heads, 'pins': pins};

String _sha(String t) => sha256.convert(utf8.encode(t)).toString();

/// A chain of [n] lines the way the writer leaves it (a map of seq -> extra fields overrides a line), and what hostd
/// answers for a pin: a page of 400 lines.
({
  List<String> chain,
  Map<String, dynamic> head,
  Map<String, dynamic> Function(AuditPin) page,
})
_longChain(int n, [Map<int, Map<String, dynamic>> extra = const {}]) {
  final chain = <String>[];
  var prev = '0' * 64;
  for (var i = 1; i <= n; i++) {
    final l = jsonEncode({
      'kind': 'k',
      'seq': i,
      'prev_hash': prev,
      ...?extra[i],
    });
    chain.add(l);
    prev = _sha(l);
  }
  final head = {'log': 'crew', 'seq': n, 'hash': prev};
  Map<String, dynamic> page(AuditPin p) => {
    'heads': <dynamic>[head],
    'pins': <dynamic>[
      {
        'log': p.log,
        'seq': p.seq,
        'status': 'ok',
        'proof': {
          'lines': chain.skip(p.seq - 1).take(400).toList(),
          'truncated': p.seq - 1 + 400 < n,
        },
      },
    ],
  };
  return (chain: chain, head: head, page: page);
}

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

  test('a pin the server holds moves on; every head is asked for', () {
    final first = applyHead(_answer(heads, const []), const [], now).pins;
    // L6: every log is pinned on every read, in batches of what the server answers.
    final args = headArgs(first, first: true);
    expect(args['all'], isTrue);
    expect((args['pins'] as List), hasLength(first.length));
    expect(headArgs(first, first: false)['all'], isNull);
    expect(headArgs(first, first: false)['logs'], isNotEmpty);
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
  });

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
    // R3-3: accepting pins the head they were shown, so the next read proves from it (no unchecked re-pin).
    final accepted = acceptHistory(first.pins, first.changes, now + 350);
    expect(accepted.firstWhere((p) => p.log == 'crew').hash, 'e' * 64);
    expect(accepted, hasLength(first.pins.length));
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
    ).status!;

    test('the real lines from the pin to the head prove it', () {
      expect(check(), 'ok');
      // The log grew while the proof was read: lines after the head are not looked at.
      expect(check(use: [...lines, lines.last]), 'ok');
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

    // L-a: the link cannot be taken off a line that follows a chained one.
    test('a line without prev_hash after a chained pin is a change', () {
      final stripped = [
        for (final (i, l) in lines.indexed)
          if (i == 1)
            jsonEncode(
              (jsonDecode(l) as Map<String, dynamic>)..remove('prev_hash'),
            )
          else
            l,
      ];
      expect(check(use: stripped), 'changed');
    });

    // N3: a page that stops short is asked to go on from its last line; one that gets nowhere is too long.
    test('a good full page that stops short of the head is more, one that gets nowhere is too_long', () {
      final big = _longChain(1000);
      String run(List<String> use, {bool truncated = true}) =>
          checkProof(
            seq: 1,
            hash: _sha(big.chain.first),
            lines: use,
            truncated: truncated,
            headSeq: 1000,
            headHash: big.head['hash'] as String,
          ).status ??
          'more';
      expect(
        checkProof(
          seq: 1,
          hash: _sha(big.chain.first),
          lines: big.chain.take(400).toList(),
          truncated: true,
          headSeq: 1000,
          headHash: big.head['hash'] as String,
        ).next?.seq,
        400,
      );
      expect(run(big.chain.take(1).toList()), 'too_long');
      expect(run(const []), 'too_long');
      // R5-1: a short page that says there is more is no progress, however far it gets.
      expect(run(big.chain.take(399).toList()), 'too_long');
      expect(run(big.chain.take(10).toList()), 'too_long');
    });

    final held = [
      AuditPin(
        log: pin['log'] as String,
        seq: pin['seq'] as int,
        hash: pin['hash'] as String,
        seen: now,
      ),
    ];
    final heads1 = {
      'log': pin['log'],
      'seq': head['seq'],
      'hash': head['hash'],
    };
    Map<String, dynamic> one(String status, Object? p) => {
      'heads': [heads1],
      'pins': [
        {'log': pin['log'], 'seq': pin['seq'], 'status': status, 'proof': p},
      ],
    };
    Future<List> judged(
      List<AuditPin> pins,
      Map<String, dynamic> reply, [
      Future<Map<String, dynamic>> Function(AuditPin)? more,
    ]) async =>
        (await judgePins(
              reply,
              pins,
              more ?? (_) async => {'pins': []},
            ))['pins']
            as List;
    Future<String> ask(
      List<AuditPin> pins,
      Map<String, dynamic> reply, [
      Future<Map<String, dynamic>> Function(AuditPin)? more,
    ]) async => (await judged(pins, reply, more)).first['status'] as String;

    test('judgePins replaces an ok that has no proof, keeps aged_out and reads pages', () async {
      expect(
        await ask(held, one('ok', {'lines': lines, 'truncated': false})),
        'ok',
      );
      expect(await ask(held, one('ok', null)), 'changed');
      expect(
        await ask(
          held,
          one('ok', {'lines': lines.take(2).toList(), 'truncated': false}),
        ),
        'changed',
      );
      expect(
        await ask(held, one('ok', {'lines': <String>[], 'truncated': true})),
        'too_long',
      );
      expect(await ask(held, one('aged_out', null)), 'aged_out');
      expect(
        await ask(held, {
          'heads': [
            {
              'log': pin['log'],
              'seq': (pin['seq'] as int) - 1,
              'hash': 'a' * 64,
            },
          ],
          'pins': [
            {'log': pin['log'], 'seq': pin['seq'], 'status': 'ok'},
          ],
        }),
        'shorter',
      );
      // A page at a time: the next page is asked for with the last line of the one before.
      final big = _longChain(1000);
      final asked = <int>[];
      final start = [
        AuditPin(log: 'crew', seq: 1, hash: _sha(big.chain.first), seen: now),
      ];
      final paged = await ask(start, big.page(start.first), (next) async {
        asked.add(next.seq);
        return big.page(next);
      });
      expect(paged, 'ok');
      expect(asked, [400, 799]);
    });

    // N1: a server that wants a pin to vanish only has to leave it out, or answer no_log.
    test('a pin the server left out, or gave no head for, is a change; no_log needs the deletion line', () async {
      expect(
        await ask(held, {
          'heads': [heads1],
          'pins': [],
        }),
        'changed',
      );
      expect(
        await ask(held, {
          'heads': [],
          'pins': [
            {
              'log': pin['log'],
              'seq': pin['seq'],
              'status': 'ok',
              'proof': {'lines': lines, 'truncated': false},
            },
          ],
        }),
        'changed',
      );
      final gone = AuditPin(
        log: 'crewmate:c9',
        seq: 4,
        hash: 'e' * 64,
        seen: now,
      );
      Future<List> both(
        List<String> crewLines,
        Map<String, dynamic> crewHead,
      ) => judged(
        [...held, gone],
        {
          'heads': [crewHead],
          'pins': [
            {
              'log': 'crew',
              'seq': pin['seq'],
              'status': 'ok',
              'proof': {'lines': crewLines, 'truncated': false},
            },
            {'log': gone.log, 'seq': gone.seq, 'status': 'no_log'},
          ],
        },
      );
      // Nothing says it was deleted: a log that went missing.
      final plain = await both(lines, heads1);
      expect(plain.map((p) => p['status']), ['ok', 'changed']);
      // The checked proof of the crew log ends with a deletion line that names the pinned line: the pin may go.
      String deletion(Map<String, dynamic>? auditHead) => jsonEncode({
        'kind': 'crewmate_deleted',
        'id': 'c9',
        'seq': (head['seq'] as int) + 1,
        'audit_head': auditHead,
        'prev_hash': sha256.convert(utf8.encode(lines.last)).toString(),
      });
      Future<List<dynamic>> decide(String del) async => (await both(
        [...lines, del],
        {
          'log': 'crew',
          'seq': (head['seq'] as int) + 1,
          'hash': sha256.convert(utf8.encode(del)).toString(),
        },
      )).map((p) => p['status']).toList();
      expect(await decide(deletion({'seq': gone.seq, 'hash': gone.hash})), [
        'ok',
        'no_log',
      ]);
      expect(await decide(deletion({'seq': gone.seq + 5, 'hash': 'f' * 64})), [
        'ok',
        'no_log',
      ]);
      // R3-2: a deletion the crew user wrote does not do it: it names another line, or no line.
      expect(await decide(deletion({'seq': gone.seq, 'hash': 'f' * 64})), [
        'ok',
        'changed',
      ]);
      expect(await decide(deletion({'seq': gone.seq - 1, 'hash': gone.hash})), [
        'ok',
        'changed',
      ]);
      expect(await decide(deletion(null)), ['ok', 'changed']);
      final ok = deletion({'seq': gone.seq, 'hash': gone.hash});
      expect(
        deletedIn([ok], 'c9', gone, head['seq'] as int),
        isFalse,
        reason: 'after the head',
      );
      expect(deletedIn([ok], 'c8', gone, (head['seq'] as int) + 1), isFalse);
    });

    // R3-2: a log dropped on a deletion that has a head again is a change, not a new log to pin.
    test(
      'a tombstoned log that has a head again is a change and is not pinned',
      () {
        final pins = applyHead(_answer(heads, const []), const [], now).pins;
        final victim = pins.firstWhere((p) => p.log != 'crew');
        final dropped = applyHead(
          _answer(const [], [
            {'log': victim.log, 'seq': victim.seq, 'status': 'no_log'},
          ]),
          pins,
          now + 1,
        );
        expect(dropped.gone, [victim.log]);
        final back = applyHead(
          _answer(heads, const []),
          dropped.pins,
          now + 2,
          dropped.gone,
        );
        expect(
          back.changes.firstWhere((c) => c.log == victim.log).status,
          'changed',
        );
        expect(back.pins.any((p) => p.log == victim.log), isFalse);
        expect(back.gone, contains(victim.log));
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

  // R4-2: a history far past the pin is proven over a few reads, each keeping what it proved: no Accept.
  test(
    'a log thousands of lines past the pin is proven over a few reads',
    () async {
      const n = 14000;
      final chain = <String>[];
      var prev = '0' * 64;
      for (var i = 1; i <= n; i++) {
        final l = jsonEncode({'kind': 'k', 'seq': i, 'prev_hash': prev});
        chain.add(l);
        prev = sha256.convert(utf8.encode(l)).toString();
      }
      final head = {'log': 'crew', 'seq': n, 'hash': prev};
      Map<String, dynamic> page(AuditPin p) => {
        'heads': [head],
        'pins': [
          {
            'log': p.log,
            'seq': p.seq,
            'status': 'ok',
            'proof': {
              'lines': chain.skip(p.seq - 1).take(400).toList(),
              'truncated': p.seq - 1 + 400 < n,
            },
          },
        ],
      };
      var pins = [
        AuditPin(
          log: 'crew',
          seq: 1,
          hash: sha256.convert(utf8.encode(chain.first)).toString(),
          seen: now,
        ),
      ];
      var reads = 0;
      while (pins.first.seq < n) {
        reads++;
        expect(reads, lessThan(6));
        final judged = await judgePins(
          page(pins.first),
          pins,
          (next) async => page(next),
        );
        final r = applyHead(judged, pins, now + reads);
        expect(r.changes, isEmpty);
        expect(r.pins.first.seq, greaterThan(pins.first.seq));
        pins = r.pins;
      }
      expect(reads, 2);
      expect(pins.first.hash, prev);
    },
  );

  // A pin dropped by a deletion is said, and says when lines never checked went with it.
  test('a pin dropped by a deletion leaves a notice, loud when it names a later line', () {
    final pins = applyHead(_answer(heads, const []), const [], now).pins;
    final victim = pins.firstWhere((p) => p.log != 'crew');
    for (final unproven in [false, true]) {
      final r = applyHead(
        _answer(const [], [
          {
            'log': victim.log,
            'seq': victim.seq,
            'status': 'no_log',
            'unproven': unproven,
          },
        ]),
        pins,
        now + 1,
      );
      expect(r.notices, hasLength(1));
      expect(
        (r.notices.first.log, r.notices.first.unproven),
        (victim.log, unproven),
      );
    }
    expect(
      decodeNotices(
        jsonEncode([
          ChainNotice(log: 'crewmate:x', unproven: true, at: now).toJson(),
        ]),
        now + 100,
      ),
      hasLength(1),
    );
    expect(
      decodeNotices(
        jsonEncode([
          ChainNotice(log: 'crewmate:x', unproven: true, at: now).toJson(),
        ]),
        now + 8 * 86400,
      ),
      isEmpty,
    );
  });

  // R5-2: a deletion found in the lines proven so far answers the no_log even while the crew log is only `more`.
  test('a deletion in the part of the crew log proven so far answers the no_log while it is still more', () async {
    const n = 20000;
    final h = 'e' * 64;
    final big = _longChain(n, {
      4: {
        'kind': 'crewmate_deleted',
        'id': 'c9',
        'audit_head': {'seq': 4, 'hash': h},
      },
    });
    final mate = AuditPin(log: 'crewmate:c9', seq: 4, hash: h, seen: now);
    final crewPin = AuditPin(
      log: 'crew',
      seq: 1,
      hash: _sha(big.chain.first),
      seen: now,
    );
    final reply = big.page(crewPin);
    // Its log is gone: no head, `no_log`.
    (reply['pins'] as List).add({
      'log': mate.log,
      'seq': 4,
      'status': 'no_log',
    });
    final first = await judgePins(reply, [
      crewPin,
      mate,
    ], (next) async => big.page(next));
    expect(
      [for (final p in first['pins'] as List) p['status']],
      ['more', 'no_log'],
    );
    expect(first['keep'] as List, isEmpty);
    final r = applyHead(first, [crewPin, mate], now + 1);
    expect(r.notices.single.unproven, isFalse);
    expect(r.changes, isEmpty);
  });

  // R6-1: a deletion planted while the crewmate's log is alive is not kept, is said, and cannot answer a later no_log.
  test(
    'a deletion planted while the log is alive is not kept and is said',
    () async {
      final h = 'e' * 64;
      final big = _longChain(1000, {
        4: {
          'kind': 'crewmate_deleted',
          'id': 'c9',
          'audit_head': {'seq': 999999, 'hash': 'f' * 64},
        },
      });
      final mate = AuditPin(log: 'crewmate:c9', seq: 4, hash: h, seen: now);
      final crewPin = AuditPin(
        log: 'crew',
        seq: 1,
        hash: _sha(big.chain.first),
        seen: now,
      );
      final reply = big.page(crewPin);
      (reply['heads'] as List).add({'log': mate.log, 'seq': 4, 'hash': h});
      (reply['pins'] as List).add({
        'log': mate.log,
        'seq': 4,
        'status': 'ok',
        'proof': null,
      });
      final first = await judgePins(reply, [
        crewPin,
        mate,
      ], (next) async => big.page(next));
      expect(
        [
          for (final c in first['contradicted'] as List)
            (c as ContradictedLine).id,
        ],
        ['c9'],
      );
      expect(first['keep'] as List, isEmpty);
      // Later its log goes: with nothing kept, that is a change.
      final moved = applyHead(first, [crewPin, mate], now + 1).pins;
      final gone = big.page(moved.firstWhere((p) => p.log == 'crew'));
      (gone['pins'] as List).add({
        'log': mate.log,
        'seq': 4,
        'status': 'no_log',
      });
      final later = await judgePins(
        gone,
        moved,
        (next) async => big.page(next),
        [for (final k in first['keep'] as List) '$k'],
      );
      expect(
        (later['pins'] as List).firstWhere(
          (p) => p['log'] == mate.log,
        )['status'],
        'changed',
      );
    },
  );

  // #1054: the line a proof reaches again after it was accepted (the pinned crew line is the first line of the next
  // proof) is not said twice; a line that cannot be listed counts as `more`.
  test('an accepted deletion line is not reported again, and one that cannot be listed is more', () async {
    const h =
        'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee';
    final planted = {
      'kind': 'crewmate_deleted',
      'id': 'c9',
      'audit_head': {'seq': 999999, 'hash': 'f' * 64},
    };
    final big = _longChain(10, {
      4: planted,
      6: {...planted, 'id': 'bad id/../x'},
    });
    final mate = AuditPin(log: 'crewmate:c9', seq: 4, hash: h, seen: now);
    final odd = AuditPin(
      log: 'crewmate:bad id/../x',
      seq: 4,
      hash: h,
      seen: now,
    );
    final crewPin = AuditPin(
      log: 'crew',
      seq: 1,
      hash: _sha(big.chain.first),
      seen: now,
    );
    final reply = big.page(crewPin);
    for (final m in [mate, odd]) {
      (reply['heads'] as List).add({'log': m.log, 'seq': 4, 'hash': h});
      (reply['pins'] as List).add({
        'log': m.log,
        'seq': 4,
        'status': 'ok',
        'proof': null,
      });
    }
    final line = ContradictedLine(id: 'c9', seq: 4, hash: _sha(big.chain[3]));
    final first = await judgePins(reply, [
      crewPin,
      mate,
      odd,
    ], (n) async => big.page(n));
    final found = first['contradicted'] as List;
    expect(found.length, 1);
    expect((found.first as ContradictedLine).hash, line.hash);
    expect(first['contradictedMore'], isTrue);
    final again = await judgePins(
      reply,
      [crewPin, mate, odd],
      (n) async => big.page(n),
      const [],
      [line],
    );
    expect(again['contradicted'] as List, isEmpty);
  });

  // #1054: the planted line is proven in one read only; the alert stays, against the pin this phone proved, until it is
  // accepted, and accepting never moves a pin.
  test('a contradicted deletion stays an alert after the read that proved it, and accepting leaves the pin alone', () {
    final pin = AuditPin(log: 'crewmate:c9', seq: 4, hash: 'e' * 64, seen: now);
    const line = ContradictedLine(
      id: 'c9',
      seq: 9,
      hash: 'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd',
    );
    final first = contradictedChanges(const [], [line], [pin], now);
    final row = first.changes.single;
    expect(
      (row.status, row.log, row.seq, row.headSeq, row.lineSeq),
      ('contradicted', 'crewmate:c9', 4, 4, 9),
    );
    expect(row.fresh, isTrue);
    // Later reads start past the planted line: nothing found, the kept one is still reported (not fresh again).
    final later = contradictedChanges(first.kept, const [], [pin], now + 500);
    expect(later.changes.single.since, now);
    expect(later.changes.single.fresh, isFalse);
    // A head the row carries is never pinned: the pin stays what was proven.
    final moved = ChainChange(
      log: pin.log,
      seq: 4,
      hash: pin.hash,
      status: 'contradicted',
      headSeq: 900,
      headHash: 'c' * 64,
      lineSeq: 9,
      lineHash: line.hash,
      since: now,
      fresh: true,
    );
    final pins = acceptHistory([pin], [moved], now + 1);
    expect(pins.length, 1);
    expect((pins.single.seq, pins.single.hash), (4, pin.hash));
    // No pin to record it against: the row has no head.
    final none = contradictedChanges(const [], [line], const [], now);
    expect(none.changes.single.headSeq, isNull);
    // The kept record survives a round trip through preferences.
    final back = ContradictedRec.fromJsonRec(
      jsonDecode(jsonEncode(first.kept.single.toJson())),
    );
    expect(
      (back?.id, back?.seq, back?.hash, back?.since),
      ('c9', 9, line.hash, now),
    );
    expect(
      ContradictedLine.fromJson({'id': '../x', 'seq': 1, 'hash': 'h'}),
      isNull,
    );
  });

  // #1054 security review (N2): the list holds 100 lines and the crew log is proven only up to the line before the first
  // that does not fit, so accepting the listed ones never clears lines nobody saw: the next read lists the rest.
  test('more contradictions than the cap are listed in turns and none is cleared unseen', () async {
    const h =
        'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee';
    final planted = {
      'kind': 'crewmate_deleted',
      'id': 'c9',
      'audit_head': {'seq': 999999, 'hash': 'f' * 64},
    };
    final big = _longChain(200, {for (var i = 10; i < 113; i++) i: planted});
    final mate = AuditPin(log: 'crewmate:c9', seq: 4, hash: h, seen: now);
    final crewPin = AuditPin(
      log: 'crew',
      seq: 1,
      hash: _sha(big.chain.first),
      seen: now,
    );
    Future<Map<String, dynamic>> ask(
      List<AuditPin> pins, [
      List<ContradictedLine> held = const [],
      List<ContradictedLine> accepted = const [],
    ]) {
      final reply = big.page(pins.firstWhere((p) => p.log == 'crew'));
      (reply['heads'] as List).add({'log': mate.log, 'seq': 4, 'hash': h});
      (reply['pins'] as List).add({
        'log': mate.log,
        'seq': 4,
        'status': 'ok',
        'proof': null,
      });
      return judgePins(
        reply,
        pins,
        (n) async => big.page(n),
        const [],
        accepted,
        held,
      );
    }

    final first = await ask([crewPin, mate]);
    final listed = [
      for (final c in first['contradicted'] as List) c as ContradictedLine,
    ];
    expect(listed.length, maxContradicted);
    expect(first['contradictedCut'], isTrue);
    expect(first['contradictedMore'], isFalse);
    final crew = (first['pins'] as List).firstWhere((p) => p['log'] == 'crew');
    expect(crew['status'], 'more');
    expect((crew['next'] as Map)['seq'], 109);
    final pins = applyHead(first, [crewPin, mate], now + 1).pins;
    expect(pins.firstWhere((p) => p.log == 'crew').seq, 109);
    // Still waiting on the person: nothing new is listed, the pin does not move.
    final again = await ask(pins, listed);
    expect(again['contradicted'] as List, isEmpty);
    expect(again['contradictedCut'], isTrue);
    // Accepted: the three that did not fit are listed.
    final next = await ask(pins, const [], listed);
    expect(
      [
        for (final c in next['contradicted'] as List)
          (c as ContradictedLine).seq,
      ],
      [110, 111, 112],
    );
    expect(next['contradictedCut'], isFalse);
  });

  // #1054 security review (N1): a deletion line the person accepted as false (or one still listed) is no answer when
  // the crewmate's log goes away later: the crew pin can be that very line, and nothing else says it was deleted.
  test('an accepted or listed false deletion line never answers the later disappearance of that log', () async {
    const h =
        'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee';
    final big = _longChain(10, {
      4: {
        'kind': 'crewmate_deleted',
        'id': 'c9',
        'audit_head': {'seq': 999999, 'hash': 'f' * 64},
      },
    });
    final line = ContradictedLine(id: 'c9', seq: 4, hash: _sha(big.chain[3]));
    final mate = AuditPin(log: 'crewmate:c9', seq: 4, hash: h, seen: now);
    // The crew pin is the line itself; the crewmate's log is gone.
    final crewPin = AuditPin(log: 'crew', seq: 4, hash: line.hash, seen: now);
    Future<String> statusWith(
      List<ContradictedLine> accepted,
      List<ContradictedLine> held,
    ) async {
      final reply = big.page(crewPin);
      (reply['pins'] as List).add({
        'log': mate.log,
        'seq': 4,
        'status': 'no_log',
      });
      final j = await judgePins(
        reply,
        [crewPin, mate],
        (n) async => big.page(n),
        const [],
        accepted,
        held,
      );
      return (j['pins'] as List).firstWhere(
            (p) => p['log'] == mate.log,
          )['status']
          as String;
    }

    expect(await statusWith([line], const []), 'changed');
    expect(await statusWith(const [], [line]), 'changed');
    // Without that, the deletion is an answer (the control).
    expect(await statusWith(const [], const []), 'no_log');
  });

  // #1054 security review (N5): a person confirms a whole list in one action: one call, not one per line (the server
  // allows ten accepts a minute), and a line it refuses stays an alert while the others are accepted.
  test(
    'a whole list is accepted in one call and a refused line stays',
    () async {
      final pin = AuditPin(
        log: 'crewmate:c9',
        seq: 4,
        hash: 'e' * 64,
        seen: now,
      );
      final r = contradictedChanges(
        const [],
        [
          for (var i = 0; i < 100; i++)
            ContradictedLine(id: 'c9', seq: 10 + i, hash: _sha('$i')),
        ],
        [pin],
        now,
      );
      final calls = <Map<String, dynamic>>[];
      final out = await acceptContradictions(r.changes, (args) async {
        calls.add(args);
        return {
          'ok': true,
          'refused': [
            {'index': 7, 'error': 'not a deletion line of the crew log'},
          ],
        };
      });
      expect(calls.length, 1);
      expect(calls.single['reason'], 'contradicted');
      expect((calls.single['lines'] as List).length, 100);
      expect(out.done.length, 99);
      expect(out.done.any((c) => c.lineSeq == 17), isFalse);
      expect(out.error, contains('not a deletion line'));
      // A call the server does not answer leaves every line an alert.
      final down = await acceptContradictions(
        r.changes,
        (args) async => throw StateError('offline'),
      );
      expect(down.done, isEmpty);
      expect(down.error, contains('offline'));
      // A row with no pin goes by its line alone (no pin at all); the overflow row (no line) is not sent.
      final byLine = <Map<String, dynamic>>[];
      final none = await acceptContradictions(
        contradictedChanges(
          const [],
          [ContradictedLine(id: 'c8', seq: 3, hash: _sha('x'))],
          const [],
          now,
          foundMore: true,
        ).changes,
        (args) async {
          byLine.add(args);
          return {'refused': []};
        },
      );
      expect(none.done.length, 1);
      expect(byLine.single['lines'], [
        {
          'log': 'crewmate:c8',
          'seq': 0,
          'hash': '0' * 64,
          'line_seq': 3,
          'line_hash': _sha('x'),
        },
      ]);
    },
  );

  // #1054 security review round 3 (S1): a listed line of a crewmate that then really went away (its log gone, its pin
  // dropped) is accepted by the line alone. Held lines were stuck for good, and a full list left no room, so the crew
  // proof stopped at the next line and a later removal of another log read as `more`, not `changed`.
  test('a listed contradiction of a crewmate that is gone is accepted by its line and the proof moves again', () async {
    final planted = {
      'kind': 'crewmate_deleted',
      'id': 'x1',
      'audit_head': {'seq': 9, 'hash': 'f' * 64},
    };
    final big = _longChain(200, {
      for (var i = 10; i < 110; i++) i: planted,
      150: {...planted, 'id': 'z1'},
    });
    final crewPin = AuditPin(
      log: 'crew',
      seq: 1,
      hash: _sha(big.chain.first),
      seen: now,
    );
    final z = AuditPin(log: 'crewmate:z1', seq: 4, hash: 'e' * 64, seen: now);
    final y = AuditPin(log: 'crewmate:y1', seq: 4, hash: 'd' * 64, seen: now);
    Future<Map<String, dynamic>> ask(
      List<ContradictedLine> accepted,
      List<ContradictedLine> listed,
    ) {
      final reply = big.page(crewPin);
      (reply['heads'] as List).add({'log': z.log, 'seq': 4, 'hash': z.hash});
      (reply['pins'] as List)
        ..add({'log': z.log, 'seq': 4, 'status': 'ok', 'proof': null})
        ..add({'log': y.log, 'seq': 4, 'status': 'no_log'});
      return judgePins(
        reply,
        [crewPin, z, y],
        (n) async => big.page(n),
        const [],
        accepted,
        listed,
      );
    }

    String statusOf(Map<String, dynamic> j, String log) =>
        (j['pins'] as List).firstWhere((p) => p['log'] == log)['status']
            as String;
    final held = [
      for (var i = 0; i < 100; i++)
        ContradictedRec(
          id: 'x1',
          seq: 10 + i,
          hash: _sha(big.chain[9 + i]),
          since: now,
        ),
    ];
    final stuck = await ask(const [], held);
    expect(stuck['contradictedCut'], isTrue);
    expect(statusOf(stuck, y.log), 'more');
    final rows = contradictedChanges(held, const [], [
      crewPin,
      z,
      y,
    ], now).changes;
    expect(rows.every((c) => c.headSeq == null), isTrue);
    final calls = <Map<String, dynamic>>[];
    final out = await acceptContradictions(rows, (args) async {
      calls.add(args);
      return {'refused': []};
    });
    expect(calls.length, 1);
    expect((calls.single['lines'] as List).length, 100);
    expect(out.done.length, 100);
    final moved = await ask([
      for (final c in out.done)
        ContradictedLine(id: 'x1', seq: c.lineSeq!, hash: c.lineHash!),
    ], const []);
    expect(moved['contradictedCut'], isFalse);
    expect(
      [
        for (final c in moved['contradicted'] as List)
          (c as ContradictedLine).id,
      ],
      ['z1'],
    );
    expect(statusOf(moved, y.log), 'changed');
  });

  // #1054 security review round 3 (S2): the accepted lines are written before the shortened list, so a second write that
  // fails leaves the line in the accepted ones (never in neither, where it could answer a later no_log).
  test(
    'accepted lines are written before the contradiction list is shortened',
    () async {
      final store = <String, String>{
        'contradicted': jsonEncode([
          ContradictedRec(
            id: 'c9',
            seq: 9,
            hash: _sha('a'),
            since: now,
          ).toJson(),
        ]),
      };
      final done = [
        ChainChange(
          log: 'crewmate:c9',
          seq: 4,
          hash: 'e' * 64,
          status: 'contradicted',
          headSeq: 4,
          headHash: 'e' * 64,
          lineSeq: 9,
          lineHash: _sha('a'),
          since: now,
          fresh: true,
        ),
      ];
      await expectLater(
        recordAcceptedContradictions(
          done: done,
          overflow: false,
          read: (n) async => store[n],
          write: (n, v) async {
            if (n == 'contradicted') throw StateError('quota');
            store[n] = v;
          },
          remove: (n) async => store.remove(n),
        ),
        throwsStateError,
      );
      expect(
        [
          for (final a in jsonDecode(store['accepted-lines']!) as List)
            a['seq'],
        ],
        [9],
      );
    },
  );

  // #1054 security review round 3 (S3): a contradiction list that cannot be written does not skip the signing-key check.
  test('a failed contradiction write still reports a changed signing key and moves no pin', () async {
    final big = _longChain(20, {
      4: {
        'kind': 'crewmate_deleted',
        'id': 'c9',
        'audit_head': {'seq': 999999, 'hash': 'f' * 64},
      },
    });
    final crewPin = AuditPin(
      log: 'crew',
      seq: 1,
      hash: _sha(big.chain.first),
      seen: now,
    );
    final mate = AuditPin(
      log: 'crewmate:c9',
      seq: 4,
      hash: 'e' * 64,
      seen: now,
    );
    final reply = big.page(crewPin);
    (reply['heads'] as List)
      ..[0] = {...(reply['heads'] as List)[0] as Map, 'key_id': 'SHA256:new'}
      ..add({'log': mate.log, 'seq': 4, 'hash': 'e' * 64});
    (reply['pins'] as List).add({
      'log': mate.log,
      'seq': 4,
      'status': 'ok',
      'proof': null,
    });
    final judged = await judgePins(reply, [
      crewPin,
      mate,
    ], (n) async => big.page(n));
    final store = <String, String>{'key': 'SHA256:old'};
    final changes = await settleRead(
      judged: judged,
      reply: reply,
      held: [crewPin, mate],
      now: now,
      heldLies: const [],
      read: (n) async => store[n],
      write: (n, v) async {
        if (n == 'contradicted') throw StateError('quota');
        store[n] = v;
      },
    );
    expect(changes.any((c) => c.status == 'key_changed'), isTrue);
    expect(changes.any((c) => c.status == 'contradicted'), isTrue);
    expect(store.containsKey('pins'), isFalse, reason: 'no pin moved');
    expect(store['key-alerted'], 'SHA256:new');
  });

  // #1054 security review round 4 (F3): the accepted history names the deletion line's seq, not the pin's (none: 0).
  test(
    'the accepted history of a pin-less contradiction names the deletion line',
    () {
      final noPin = ChainChange(
        log: 'crewmate:c9',
        seq: 0,
        hash: '',
        status: 'contradicted',
        lineSeq: 12,
        lineHash: _sha('a'),
        since: now,
        fresh: true,
      );
      expect(acceptedEntry(noPin, now).seq, 12);
      final changed = ChainChange(
        log: 'crew',
        seq: 7,
        hash: 'e' * 64,
        status: 'changed',
        since: now,
        fresh: true,
      );
      expect(acceptedEntry(changed, now).seq, 7);
    },
  );

  // #1054 security review (N4): every row says what it is, with the line's seq; the overflow row is not a crewmate.
  test(
    'the overflow row is a row of its own and the others carry the line seq',
    () {
      final pin = AuditPin(
        log: 'crewmate:c9',
        seq: 4,
        hash: 'e' * 64,
        seen: now,
      );
      final r = contradictedChanges(
        const [],
        [
          ContradictedLine(id: 'c9', seq: 9, hash: _sha('a')),
          ContradictedLine(id: 'c9', seq: 12, hash: _sha('b')),
        ],
        [pin],
        now,
        foundMore: true,
      );
      expect([for (final c in r.changes) c.lineSeq], [9, 12, null]);
      expect(r.changes.last.log, 'crew');
      expect(r.more, isTrue);
    },
  );

  // #1054 security review (N3): the list is written before the crew pin moves; a write that fails leaves the pins where
  // they were, so the line is proven again, never lost.
  test('a contradiction list that cannot be written is reported and nothing else is kept', () async {
    final written = <String, String>{};
    final rec = ContradictedRec(id: 'c9', seq: 9, hash: _sha('a'), since: now);
    final ok = await keepContradictions(
      (k, v) async => written[k] = v,
      listKey: 'list',
      moreKey: 'more',
      kept: [rec],
      more: true,
    );
    expect(ok, isTrue);
    expect(written.keys, ['list', 'more']);
    final failing = <String>[];
    final lost = await keepContradictions(
      (k, v) async {
        failing.add(k);
        throw StateError('quota');
      },
      listKey: 'list',
      moreKey: 'more',
      kept: [rec],
      more: true,
    );
    expect(lost, isFalse);
    expect(failing, ['list']);
  });

  // R6-1: a kept line is dropped when its id's log shows a head again, so it cannot match a reused id.
  test('a kept deletion line is dropped when its id is seen again and cannot match the reused id', () async {
    final stale = jsonEncode({
      'kind': 'crewmate_deleted',
      'id': 'ghost',
      'seq': 2,
      'audit_head': {'seq': 1, 'hash': 'a' * 64},
    });
    final big = _longChain(10);
    final crewPin = AuditPin(
      log: 'crew',
      seq: 1,
      hash: _sha(big.chain.first),
      seen: now,
    );
    final reply = big.page(crewPin);
    (reply['heads'] as List).add({
      'log': 'crewmate:ghost',
      'seq': 3,
      'hash': 'b' * 64,
    });
    final seen = await judgePins(
      reply,
      [crewPin],
      (next) async => big.page(next),
      [stale],
    );
    expect(seen['keep'] as List, isEmpty);
    final ghost = AuditPin(
      log: 'crewmate:ghost',
      seq: 3,
      hash: 'b' * 64,
      seen: now,
    );
    final gone = big.page(crewPin);
    (gone['pins'] as List).add({
      'log': ghost.log,
      'seq': 3,
      'status': 'no_log',
    });
    final later = await judgePins(
      gone,
      [crewPin, ghost],
      (next) async => big.page(next),
      [for (final k in seen['keep'] as List) '$k'],
    );
    expect((later['pins'] as List).last['status'], 'changed');
    // A line not contradicted is kept.
    final kept = await judgePins(
      big.page(crewPin),
      [crewPin],
      (next) async => big.page(next),
      [stale],
    );
    expect(kept['keep'], [stale]);
  });

  // R5-1: a writer that outpaces the reads leaves the log in `more` with a gap that does not shrink: a banner says so.
  test(
    'a log that stays in more with a gap that does not shrink is called behind',
    () async {
      final first = _longChain(20000);
      var pins = [
        AuditPin(log: 'crew', seq: 1, hash: _sha(first.chain.first), seen: now),
      ];
      final j1 = await judgePins(
        first.page(pins.first),
        pins,
        (n) async => first.page(n),
      );
      final p1 = (j1['pins'] as List).first as Map<String, dynamic>;
      expect((p1['status'], p1['gap']), ('more', 20000 - 12769));
      final b1 = updateBehind(const [], [p1], now);
      expect(b1.shown, isEmpty);
      pins = applyHead(j1, pins, now).pins;
      final second = _longChain(40000);
      final j2 = await judgePins(
        second.page(pins.first),
        pins,
        (n) async => second.page(n),
      );
      final p2 = (j2['pins'] as List).first as Map<String, dynamic>;
      expect(p2['status'], 'more');
      expect(p2['gap'] as int, greaterThan(p1['gap'] as int));
      final b2 = updateBehind(b1.recs, [p2], now + 60);
      expect(b2.shown.single.log, 'crew');
      expect(
        updateBehind(b2.recs, [
          {'log': 'crew', 'status': 'ok'},
        ], now + 120).recs,
        isEmpty,
      );
      expect(isBehind(1, now, now + 90000, 1, null), isTrue);
    },
  );

  // #1169: more pins than one batch. A log whose pin sits in a later batch is pinned only at a head the read proved it
  // against; a head only another reply named (the first one carries the head of every log) is never pinned.
  test(
    'a pin of a later batch is never moved to a head another reply named',
    () async {
      final ids = [
        for (var i = 0; i < 70; i++)
          'crewmate:c${i.toString().padLeft(2, '0')}',
      ];
      final chains = {
        for (final id in ids)
          id: _longChain(5, {
            1: {'id': id},
          }).chain,
      };
      Map<String, dynamic> headOf(String id) => {
        'log': id,
        'seq': 5,
        'hash': _sha(chains[id]![4]),
      };
      final held = [
        for (final id in ids)
          AuditPin(log: id, seq: 3, hash: _sha(chains[id]![2]), seen: now),
      ];
      final target = ids.last;
      expect(held.indexWhere((p) => p.log == target), greaterThanOrEqualTo(64));
      final forged = 'f' * 64;
      var asked = 0;
      Future<Map<String, dynamic>> call(Map<String, dynamic> args) async {
        asked++;
        final first = args['all'] == true;
        final wanted = first ? ids : (args['logs'] as List).cast<String>();
        return {
          'heads': [
            for (final id in wanted)
              if (first && id == target)
                {...headOf(id), 'hash': forged}
              else
                headOf(id),
          ],
          'pins': [
            for (final p in (args['pins'] as List).cast<Map<String, dynamic>>())
              {
                'log': p['log'],
                'seq': p['seq'],
                'status': 'ok',
                'proof': {
                  'lines': chains[p['log']]!
                      .skip((p['seq'] as int) - 1)
                      .toList(),
                  'truncated': false,
                },
              },
          ],
        };
      }

      final reply = await askHeads(held, call);
      expect(asked, 2);
      final judged = await judgePins(
        reply,
        held,
        (next) => call(headArgs([next], first: false)),
      );
      final pins = applyHead(judged, held, now).pins;
      expect(pins.any((p) => p.hash == forged), isFalse);
      // Every pin that moved is at the head the reply that proved it named.
      for (final p in pins) {
        expect(
          p.seq == 3 || (p.seq == 5 && p.hash == headOf(p.log)['hash']),
          isTrue,
          reason: p.log,
        );
      }
      final first = pins.firstWhere((p) => p.log == ids.first);
      expect((first.seq, first.hash), (5, headOf(ids.first)['hash']));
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
