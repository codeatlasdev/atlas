// The `merge_ready` entry as hostd serializes it (`crew::tests::prs`, `testdata/crew/`).
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/chat/action/trigger_action.dart';
import 'package:atlas_mobile/features/crew/chat/watch_pr_row.dart';
import 'package:atlas_mobile/features/crew/run/merge_ready_rows.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'support/demo_harness.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

class _Computer implements Transport {
  _Computer({this.caps = const []});
  final List<String> caps;
  final sent = <Map<String, dynamic>>[];
  final _in = StreamController<String>.broadcast();
  @override
  Stream<String> get incomingLines => _in.stream;
  @override
  Future<void> close() => _in.close();
  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    sent.add(m);
    final reply = {
      'id': m['id'],
      'ok': true,
      'data': m['cmd'] == 'info' ? {'proto': kAppProto, 'caps': caps} : {},
    };
    scheduleMicrotask(() => _in.add(jsonEncode(reply)));
  }
}

Future<void> _pumpRows(
  WidgetTester t,
  _Computer computer,
  AttentionEntry entry,
) async {
  await t.binding.setSurfaceSize(const Size(393, 852));
  await t.pumpWidget(
    demoWrap(
      Scaffold(
        body: Consumer(
          builder: (_, ref, _) {
            ref.watch(connectionNotifierProvider(_mac));
            return SingleChildScrollView(
              child: MergeReadyRows(
                item: (device: _mac, entry: entry, readAt: DateTime.now()),
              ),
            );
          },
        ),
      ),
      const [_mac],
      transport: () => computer,
    ),
  );
  await settle(t);
}

void main() {
  test('the entry reads as its pull requests, the failing one blocked', () {
    final entry = parseAttention(
      jsonDecode(
        File('../../testdata/crew/crew_attention_merge_ready.json')
            .readAsStringSync(),
      ),
    )!.single;
    expect(entry.kind, AttentionKind.mergeReady);
    expect(entry.ready, 2);
    expect(entry.prs.where((p) => p.mergeable).map((p) => p.head), [
      'a1',
      'c1',
    ]);
    expect(entry.prs[1].blocker, 'checks_failed');
  });

  testWidgets('Dismiss puts every task of the entry away', (t) async {
    final computer = _Computer();
    final entry = parseAttention(
      jsonDecode(
        File('../../testdata/crew/crew_attention_merge_ready.json')
            .readAsStringSync(),
      ),
    )!.single;
    await t.binding.setSurfaceSize(const Size(393, 852));
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: Consumer(
            builder: (_, ref, _) {
              ref.watch(connectionNotifierProvider(_mac));
              return SingleChildScrollView(
                child: MergeReadyRows(
                  item: (device: _mac, entry: entry, readAt: DateTime.now()),
                ),
              );
            },
          ),
        ),
        const [_mac],
        transport: () => computer,
      ),
    );
    await settle(t);
    await t.ensureVisible(find.text('Dismiss'));
    await t.tap(find.text('Dismiss'));
    await settle(t);
    expect(
      [
        for (final m in computer.sent)
          if (m['cmd'] == 'crew_attention_dismiss') m['args']['task'],
      ],
      ['t1', 't2', 't3'],
    );
  });

  testWidgets('a proposed watch says which pull request it is', (t) async {
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: AddTriggerAction(
            action: TaskAction.fromJson({
              'kind': 'add_trigger',
              'trigger': {
                'type': 'github',
                'repo': 'o/r',
                'pr': 7,
                'events': ['ci_failed'],
              },
              'prompt': 'p',
              'reason': 'r',
            }),
            crewmateId: 'c1',
            busy: false,
            onAdd: () {},
            onSkip: () {},
          ),
        ),
        const [],
      ),
    );
    await settle(t);
    expect(find.text('Watching PR #7 in o/r'), findsOneWidget);
  });

  testWidgets('a ready one says its gate and checks', (t) async {
    final entry = parseAttention({
      'entries': [
        {
          'id': 'merge_ready:o/r',
          'kind': 'merge_ready',
          'ready': 1,
          'prs': [
            {
              'url': 'https://github.com/o/r/pull/1',
              'number': 1,
              'crewmate_name': 'Nami',
              'gate': 'passed',
              'checks': {'ran': 3, 'skipped': 0},
              'can_merge': true,
            },
          ],
        },
      ],
    })!.single;
    await _pumpRows(t, _Computer(), entry);
    expect(find.text('Nami · Gate passed · 3 checks passed'), findsOneWidget);
  });

  testWidgets('one GitHub could not be asked about offers Retry, not Merge', (
    t,
  ) async {
    final entry = parseAttention({
      'entries': [
        {
          'id': 'merge_ready:o/r',
          'kind': 'merge_ready',
          'ready': 0,
          'prs': [
            {
              'url': 'https://github.com/o/r/pull/1',
              'number': 1,
              'can_merge': true,
              'blocker': {'code': 'unreachable', 'detail': 'timeout'},
            },
          ],
        },
      ],
    })!.single;
    // Nothing to press: it is listed and counts for nothing.
    expect(entry.asks, isFalse);
    final computer = _Computer();
    await _pumpRows(t, computer, entry);
    expect(find.text('Merge'), findsNothing);
    await t.tap(find.text('Retry'));
    await settle(t);
    expect([
      for (final m in computer.sent) m['cmd'],
    ], contains('crew_prs_ready'));
  });

  testWidgets('the switch is on for the pull request the watch names', (
    t,
  ) async {
    final watch =
        (jsonDecode(
                      File('../../testdata/crew/crew_pr_watch.json')
                          .readAsStringSync(),
                    )['triggers']
                    as List)
                .single
            as Map<String, dynamic>;
    for (final (n, on) in [(7, true), (8, false)]) {
      await t.pumpWidget(
        demoWrap(
          Scaffold(
            body: WatchPrRow(
              key: ValueKey(n),
              url: 'https://github.com/o/r/pull/$n',
              device: _mac,
              crewmateId: 'c1',
              crewmateName: 'Nami',
              triggers: [Trigger.fromJson(watch)],
            ),
          ),
          const [_mac],
          transport: () => _Computer(caps: const ['crew_prs']),
        ),
      );
      await settle(t);
      expect(t.widget<SwitchListTile>(find.byType(SwitchListTile)).value, on);
    }
  });
}
