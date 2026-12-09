import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/chat/action_card.dart';

import 'support/demo_harness.dart';

// The card of a task a restart cut short in the middle of calls that act outside its work tree (D2 of the crew
// roadmap). The action is the real Rust `TaskAction` (testdata/crew/task_actions.json).
void main() {
  const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

  testWidgets(
    'the card lists each command and offers both answers and a cancel',
    (t) async {
      final all = jsonDecode(
        File('../../testdata/crew/task_actions.json').readAsStringSync(),
      ) as List;
      final action = (all.firstWhere(
        (e) => e['kind'] == 'uncertain_call',
      ) as Map).cast<String, dynamic>();
      final task = CrewmateTask.fromJson({
        'id': 'task-1',
        'ts': 1700000000,
        'source': 'desktop',
        'prompt': 'open a PR',
        'state': 'waiting_action',
        'action': action,
      });
      await t.pumpWidget(
        demoWrap(
          Scaffold(
            body: SingleChildScrollView(
              child: TaskActionCard(
                task: task,
                device: mac,
                crewmateId: 'crewmate-1',
              ),
            ),
          ),
          [mac],
        ),
      );
      await settle(t);
      expect(
        find.textContaining('interrupted in the middle of calls'),
        findsOneWidget,
      );
      expect(
        find.text('gh api -X POST repos/o/r/issues -f title=Bug'),
        findsOneWidget,
      );
      expect(find.text('It happened'), findsOneWidget);
      expect(find.text('It did not happen'), findsOneWidget);
      expect(find.text('Cancel task'), findsOneWidget);
      // A card this build knows is never the "update Atlas" one.
      expect(find.text('Update Atlas to see this'), findsNothing);
    },
  );
}
