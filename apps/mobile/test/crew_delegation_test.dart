import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/chat/action_card.dart';
import 'package:atlas_mobile/features/crew/crew_delegation.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

import 'support/demo_harness.dart';

// Delegation (#694). The payloads are what the Rust serializers wrote: `task_actions.json` (the `delegation` card, from
// `TaskAction`) and `crewmate_tasks.json` (a delegated child, the parent that waits for it and the held card, from the
// real `Task` serializer). Only the connection is a fake, and it records what is sent.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

dynamic _json(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync());

CrewmateTask _task(String id) => CrewmateTask.fromJson(
  (((_json('crewmate_tasks.json') as Map)['tasks'] as List).firstWhere(
    (t) => t['id'] == id,
  )) as Map<String, dynamic>,
);

CrewmateEntry _crewmate(String id, String name, {String? running}) =>
    CrewmateEntry.fromJson({
      'id': id,
      'name': name,
      'role': 'r',
      'agent': 'claude',
      'approval': 'auto',
      'state': 'working',
      if (running != null) 'running_task': {'id': running, 'pane': 'p'},
    });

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
    final data = m['cmd'] == 'info'
        ? {'proto': kAppProto}
        : <String, Object?>{};
    scheduleMicrotask(
      () => _in.add(jsonEncode({'id': m['id'], 'ok': true, 'data': data})),
    );
  }
}

void main() {
  final l = lookupAppLocalizations(const Locale('en'));

  group('the contract: what the real serializer wrote', () {
    test('a delegated task names its parent, and what it may spend', () {
      final t = _task('task-review');
      expect(t.source, 'delegation');
      expect(t.delegatedFrom, 'crewmate-1');
      expect((t.budgetTokens, t.budgetUsd, t.wallMinutes), (400000, 1.5, 30));
      expect(t.waitingOnChild, isNull);
    });

    test('a task that delegated with wait says which task it waits for', () {
      final t = _task('task-builder');
      expect(t.waitingOnChild, 'task-review');
      expect(t.delegatedFrom, isNull);
      // An approval wait is not a delegation wait.
      expect(_task('task-held').waitingOnChild, isNull);
    });

    test(
      'the held delegation is a card this build knows, with the request',
      () {
        final a = TaskAction.fromJson(
          ((_json('task_actions.json') as List).firstWhere(
            (a) => a['kind'] == 'delegation',
          )) as Map<String, dynamic>,
        );
        expect(a.known, isTrue);
        expect((a.fromName, a.fromCrewmate), ('Builder', 'crewmate-1'));
        expect(a.objective, 'review PR 7');
      },
    );
  });

  group('the lines of a task', () {
    final crewmates = [
      _crewmate('crewmate-1', 'Builder'),
      _crewmate('crewmate-2', 'Reviewer', running: 'task-review'),
    ];

    test(
      'a delegated task says who delegated it, an unknown parent nothing',
      () {
        expect(
          delegatedByText(l, _task('task-review'), crewmates),
          'Delegated by Builder',
        );
        expect(delegatedByText(l, _task('task-review'), const []), isNull);
        expect(delegatedByText(l, _task('task-builder'), crewmates), isNull);
      },
    );

    test(
      'a waiting task names the crewmate running its child, else says so',
      () {
        expect(
          waitingForText(l, _task('task-builder'), crewmates),
          'Waiting for Reviewer',
        );
        expect(
          waitingForText(l, _task('task-builder'), [
            _crewmate('crewmate-1', 'B'),
          ]),
          'Waiting for a delegated task',
        );
        expect(waitingForText(l, _task('task-review'), crewmates), isNull);
      },
    );
  });

  testWidgets(
    'the card quotes the request and Allow and Deny answer with the words hostd takes',
    (t) async {
      final computer = _Computer();
      await t.binding.setSurfaceSize(const Size(393, 852));
      await t.pumpWidget(
        demoWrap(
          Consumer(
            builder: (_, ref, _) {
              ref.watch(connectionNotifierProvider(_mac));
              return TaskActionCard(
                task: _task('task-held-delegation'),
                device: _mac,
                crewmateId: 'crewmate-2',
              );
            },
          ),
          const [_mac],
          transport: () => computer,
        ),
      );
      await settle(t);
      expect(find.textContaining('Builder asked'), findsOneWidget);
      expect(find.text('review PR 7'), findsOneWidget);
      expect(find.text('Update Atlas to see this'), findsNothing);
      // The context and the paths the recipient will read are one tap away, counted on the line.
      expect(find.text('Context: 54 characters, 1 paths'), findsOneWidget);
      await t.tap(find.text('Context: 54 characters, 1 paths'));
      await settle(t);
      expect(
        find.text('the branch is feat/x; the failing test is in crew/tests'),
        findsOneWidget,
      );
      expect(find.text('crates/atlas-host/src/crew'), findsOneWidget);

      await t.tap(find.text('Allow'));
      await settle(t);
      await t.tap(find.text('Deny'));
      await settle(t);
      final answers = computer.sent
          .where((m) => m['cmd'] == 'crewmate_action_answer')
          .toList();
      expect(answers.map((m) => m['args']['value']), ['allow', 'deny']);
      expect(
        answers.first['args'],
        containsPair('task', 'task-held-delegation'),
      );
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );
}
