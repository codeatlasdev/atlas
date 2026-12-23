// The `merge_ready` entry as hostd serializes it (`crew::tests::prs`, `testdata/crew/`).
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/chat/action/trigger_action.dart';
import 'package:atlas_mobile/features/crew/run/merge_ready_rows.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'support/demo_harness.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

class _Computer implements Transport {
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
      'data': m['cmd'] == 'info' ? {'proto': kAppProto} : {},
    };
    scheduleMicrotask(() => _in.add(jsonEncode(reply)));
  }
}

void main() {
  test('the entry reads as its pull requests, the failing one blocked', () {
    final entry = parseAttention(
      jsonDecode(
        File(
          '../../testdata/crew/crew_attention_merge_ready.json',
        ).readAsStringSync(),
      ),
    )!.single;
    expect(entry.kind, AttentionKind.mergeReady);
    expect(entry.ready, 2);
    expect(entry.prs.where((p) => p.mergeable).map((p) => p.head), ['a1', 'c1']);
    expect(entry.prs[1].blocker, 'checks_failed');
  });

  testWidgets('Dismiss puts every task of the entry away', (t) async {
    final computer = _Computer();
    final entry = parseAttention(
      jsonDecode(
        File(
          '../../testdata/crew/crew_attention_merge_ready.json',
        ).readAsStringSync(),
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
}
