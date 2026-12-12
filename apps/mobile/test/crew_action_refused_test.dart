import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/chat/action_card.dart';

import 'support/demo_harness.dart';

// A second answer to a card is refused by hostd ("this task is not waiting for an answer", #1119). The refusal is the
// reply the real hostd gave (`testdata/crew/crew_action_answer_refused.json`, written by crates/atlas-host's
// `a_second_answer_while_the_runner_has_not_taken_the_first_is_refused`), the card is the real `choose` action
// (`task_actions.json`); only the connection is a fake, and it replies with that refusal to the answer. What the owner
// sees: hostd's sentence on the card, and the card still there to be answered.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

dynamic _json(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync());

/// A computer that refuses every `crewmate_action_answer` with the recorded reply and answers the rest with `{}`.
class _Refusing implements Transport {
  _Refusing(this.refusal);
  final Map<String, dynamic> refusal;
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
    final reply = m['cmd'] == 'crewmate_action_answer'
        ? {'id': m['id'], ...refusal}
        : {
            'id': m['id'],
            'ok': true,
            'data': m['cmd'] == 'info' ? {'proto': kAppProto} : {},
          };
    scheduleMicrotask(() => _in.add(jsonEncode(reply)));
  }
}

void main() {
  testWidgets(
    'a refused second answer shows hostd\'s sentence and keeps the card to answer',
    (t) async {
      final refusal = (_json('crew_action_answer_refused.json') as Map)
          .cast<String, dynamic>();
      expect(refusal['ok'], false);
      final computer = _Refusing(refusal);
      final choose = (_json('task_actions.json') as List).firstWhere(
        (a) => a['kind'] == 'choose',
      );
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
                  'action': choose,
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
      expect(find.text('Which deployment target?'), findsOneWidget);
      expect(find.text(refusal['error'] as String), findsNothing);

      await t.tap(find.text('production'));
      await settle(t);

      final answers = computer.sent
          .where((m) => m['cmd'] == 'crewmate_action_answer')
          .toList();
      expect(answers, hasLength(1));
      expect(answers.single['args'], containsPair('value', 'production'));
      expect(find.text(refusal['error'] as String), findsOneWidget);
      // The card is still the live one: the options can be tapped again once the task update says what happened.
      expect(find.text('Which deployment target?'), findsOneWidget);
      await t.tap(find.text('staging'));
      await settle(t);
      expect(
        computer.sent.where((m) => m['cmd'] == 'crewmate_action_answer'),
        hasLength(2),
        reason: 'a refusal must not lock the card',
      );
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );
}
