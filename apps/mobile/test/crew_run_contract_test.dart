import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_run.dart';

// The run events (`crew_run`), the `crew_run_since` reply and the attention list (`crew_attention`, N2 #696) as hostd's
// own serializer writes them: the fixtures are produced by Rust (UPDATE_FIXTURES=1 cargo test -p atlas-host
// crew::tests::run_events), never by hand; the desktop reads the same files.
List<dynamic> list(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as List<dynamic>;
Map<String, dynamic> obj(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

RunState fold(List<dynamic> lines) {
  var s = const RunState();
  for (final raw in lines) {
    final out = s.apply(RunLine.tryParse(raw)!);
    expect(out.gap, isFalse);
    s = out.state;
  }
  return s;
}

void main() {
  test(
    'a headless claude task folds into one row per call with its status',
    () {
      final s = fold(list('crew_run_headless.json'));
      expect(s.rows.map((r) => (r.callId, r.summary, r.status, r.durationMs)), [
        (
          'toolu_015XxziyuBCXkka8QToWCA9m',
          'ls missing-dir',
          ToolStatus.failed,
          1250,
        ),
        ('toolu_01KZwecLS2W3ZcDgGxgXkJzE', 'ls -1', ToolStatus.ok, 1250),
      ]);
      expect(s.phase, 'done');
      expect(s.text, contains('a.txt'));
    },
  );

  test('a terminal task reads the same: no result is not a failure', () {
    final s = fold(list('crew_run_terminal.json'));
    expect(s.rows.map((r) => (r.callId, r.status)), [
      ('toolu_t1', ToolStatus.ok),
      ('toolu_t2', ToolStatus.failed),
    ]);
  });

  test('a call that has not ended is running and is the current one', () {
    final s = fold(list('crew_run_headless.json').sublist(0, 2));
    expect(s.current?.status, ToolStatus.running);
    expect(s.current?.summary, 'ls missing-dir');
  });

  test('held calls are listed until resolved', () {
    final lines = list('crew_run_approval.json');
    final firstHeld = lines.indexWhere(
      (l) => l['event']['type'] == 'approval_held',
    );
    expect(fold(lines.sublist(0, firstHeld + 1)).held, {'req-1': 'Bash'});
    expect(fold(lines).held, isEmpty);
  });

  test('a skipped number is a gap and the since reply fills it', () {
    final lines = list('crew_run_headless.json');
    final out = const RunState().apply(RunLine.tryParse(lines[2])!);
    expect(out.gap, isTrue);
    final since = obj('crew_run_since.json');
    final s = const RunState().applySince(since);
    expect(s.seq, 2);
    expect(s.more, isTrue);
    expect(
      s.apply(RunLine.tryParse(list('crew_run_terminal.json')[2])!).gap,
      isFalse,
    );
  });

  test('what a newer hostd sends is tolerated', () {
    final line = RunLine.tryParse({
      'seq': 1,
      'task_id': 't',
      'event': {'type': 'plan_updated'},
    })!;
    expect(line.event, isA<RunUnknown>());
    expect(const RunState().apply(line).state.seq, 1);
    expect(RunLine.tryParse({'task_id': 't'}), isNull);
  });

  test(
    'the attention list keeps hostd order and says what answering means',
    () {
      final mixed = parseAttention(obj('crew_attention_mixed.json'))!;
      expect(mixed.map((e) => (e.kind, e.crewmateName)), [
        (AttentionKind.approval, 'Pat'),
        (AttentionKind.card, 'Gerente'),
      ]);
      expect(mixed[0].answer.via, 'agent_approve');
      expect(mixed[0].answer.values, ['allow', 'deny']);
      expect(mixed[1].answer.values, ['A', 'B']);
      expect(mixed[0].age(DateTime(2026), DateTime(2026)).inSeconds, 42);
      final cards = parseAttention(obj('crew_attention_cards.json'))!;
      expect(cards, hasLength(13));
      expect(
        cards.firstWhere((e) => e.actionKind == 'budget').kind,
        AttentionKind.budget,
      );
      expect(
        parseAttention(obj('crew_attention_failed.json'))![0].answer.via,
        'crewmate_task',
      );
      expect(parseAttention({'entries': 'x'}), isNull);
      expect(attentionPushCount(obj('crew_attention_event.json')), 3);
    },
  );

  // #984: hostd restarted with a task's events file full, so its numbers went back below what clients hold; the run
  // after it says so with a `gen`. The fixture is the real serializer's.
  group('the numbering that started over', () {
    final restarted = list('crew_run_generation.json');

    test('a phone that held seq 300 follows the new run', () {
      var s = RunState(
        seq: 300,
        phase: 'running',
        items: [
          ToolRow(
            callId: 'old',
            tool: 'Bash',
            status: ToolStatus.running,
            startedAt: 1,
          ),
        ],
      );
      for (final raw in restarted) {
        final out = s.apply(RunLine.tryParse(raw)!);
        expect(out.gap, isFalse);
        s = out.state;
      }
      expect(s.seq, 103);
      expect(s.gen, 1700000000000);
      expect(s.phase, 'running');
      expect(s.rows, isEmpty);
    });

    test('the same generation again, or an older one, changes nothing', () {
      final first = const RunState(seq: 300)
          .apply(RunLine.tryParse(restarted[0])!)
          .state;
      expect(first.apply(RunLine.tryParse(restarted[0])!).state, same(first));
      final older = {...(restarted[0] as Map), 'seq': 50}..remove('gen');
      expect(first.apply(RunLine.tryParse(older)!).state, same(first));
    });

    test('a phone that was behind reads the stored events and follows on', () {
      final since = obj('crew_run_since.json');
      final s = const RunState().applySince(since);
      final next = s.apply(
        RunLine.tryParse({...(restarted[0] as Map), 'seq': 3})!,
      );
      expect(next.gap, isFalse);
      expect(next.state.gen, 1700000000000);
      expect(next.state.rows, hasLength(1));
    });
  });
}
