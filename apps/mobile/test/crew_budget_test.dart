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
import 'package:atlas_mobile/features/crew/crew_budget.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

import 'support/demo_harness.dart';

// Budgets that stop work (#692). The payloads are what the Rust serializers wrote: `task_actions.json` (the `budget`
// card, from `TaskAction`) and `crewmate_budget.json` (a listed crewmate over budget and a task its owner stopped, from a
// real hostd: crates/atlas-host/src/crew/tests/budget.rs). Only the connection is a fake, and it records what is sent.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

dynamic _json(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync());

TaskAction _card() => TaskAction.fromJson(
  ((_json('task_actions.json') as List).firstWhere(
    (a) => a['kind'] == 'budget',
  )) as Map<String, dynamic>,
);

CrewmateEntry _entry({Map<String, dynamic> over = const {}}) =>
    CrewmateEntry.fromJson({
      'id': 'c1',
      'name': 'Ana',
      'role': 'r',
      'agent': 'omp',
      'approval': 'auto',
      'state': 'needs_you',
      ...((_json('crewmate_budget.json') as Map)['crewmate'] as Map)
          .cast<String, dynamic>(),
      ...over,
    });

/// A computer that answers every command with `{}` and keeps what it was asked.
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
  group('the contract: what the real serializer wrote', () {
    test('the budget card is a card this build knows, with its numbers', () {
      final a = _card();
      expect(a.known, isTrue);
      expect(a.limit, 'tokens_per_day');
      expect((a.used, a.max), (2150000.0, 2000000.0));
    });

    test(
      'a listed crewmate over budget carries its limits and what it used',
      () {
        final e = _entry();
        expect(e.overBudget, isTrue);
        expect(e.budget!.over, ['tasks_per_day']);
        expect(e.budget!.usedTasks, 1);
        expect(e.budget!.limits['tokens_per_day'], 2000000);
        expect(e.budget!.limits['wall_minutes_per_task'], 60);
        expect(e.budget!.usdReported, isTrue);
        // A crewmate nothing limits has neither.
        final free = CrewmateEntry.fromJson({
          'id': 'c2',
          'name': 'Bo',
          'role': 'r',
          'agent': 'claude',
          'approval': 'auto',
          'state': 'idle',
        });
        expect((free.overBudget, free.budget), (false, null));
      },
    );

    test('a dollar limit on a crewmate that records no cost is inert', () {
      expect(_entry().budget!.usdLimitIsInert, isFalse);
      final inert = _entry(
        over: {
          'budget': {
            ...(((_json('crewmate_budget.json') as Map)['crewmate']
                        as Map)['budget']
                    as Map)
                .cast<String, dynamic>(),
            'usd_reported': false,
          },
        },
      );
      expect(inert.budget!.usdLimitIsInert, isTrue);
    });
  });

  group('what a task ended with', () {
    CrewmateTask task(Map<String, dynamic> j) => CrewmateTask.fromJson({
      'id': 't',
      'ts': 1,
      'source': 'mobile',
      'prompt': 'p',
      ...j,
    });

    test('is worded in the app\'s language for the endings hostd names', () {
      final l = lookupAppLocalizations(const Locale('en'));
      final stopped = task({
        ...((_json('crewmate_budget.json') as Map)['stopped_task'] as Map)
            .cast<String, dynamic>(),
        'error': 'Interrompida no cartão de orçamento.',
      });
      expect(taskErrorText(l, stopped), 'Stopped from its budget card.');
      final wall = task({
        'state': 'failed',
        'error': 'x',
        'error_code': 'crew.budget.wall_time',
        'run': {
          'budget': {'wall_minutes': 1},
        },
      });
      expect(
        taskErrorText(l, wall),
        'Stopped: this task ran for its limit of 1 minute.',
      );
      expect(
        taskErrorText(l, task({'state': 'failed', 'error': 'boom'})),
        'boom',
      );
      // Without the limit on the record the sentence hostd wrote is what there is.
      expect(
        taskErrorText(
          l,
          task({
            'state': 'failed',
            'error': 'x',
            'error_code': 'crew.budget.wall_time',
          }),
        ),
        'x',
      );
    });
  });

  testWidgets(
    'the card says what is used up and Raise and Stop answer with the words hostd takes',
    (t) async {
      final computer = _Computer();
      await t.binding.setSurfaceSize(const Size(393, 852));
      await t.pumpWidget(
        demoWrap(
          Consumer(
            builder: (_, ref, _) {
              ref.watch(connectionNotifierProvider(_mac));
              return TaskActionCard(
                task: CrewmateTask.fromJson({
                  'id': 't1',
                  'ts': 1,
                  'source': 'mobile',
                  'prompt': 'p',
                  'state': 'waiting_action',
                  'action': ((_json('task_actions.json') as List).firstWhere(
                    (a) => a['kind'] == 'budget',
                  )),
                }),
                device: _mac,
                crewmateId: 'c1',
              );
            },
          ),
          const [_mac],
          transport: () => computer,
        ),
      );
      await settle(t);
      expect(find.text('The daily tokens are used up'), findsOneWidget);
      expect(
        find.textContaining('2,150,000 of 2,000,000 tokens today'),
        findsOneWidget,
      );

      await t.tap(find.text('Raise for today'));
      await settle(t);
      await t.tap(find.text('Stop task'));
      await settle(t);
      final answers = computer.sent
          .where((m) => m['cmd'] == 'crewmate_action_answer')
          .toList();
      expect(answers.map((m) => m['args']['value']), ['raise', 'stop']);
      expect(answers.first['args'], containsPair('task', 't1'));
      expect(answers.first['args'], contains('command_id'));
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );
}
