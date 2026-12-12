import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/chat/action_card.dart';
import 'package:atlas_mobile/features/crew/chat/approval_bubble.dart';
import 'package:atlas_mobile/features/crew/permissions/approval_actions.dart';

import 'support/demo_harness.dart';

// A call of a codex crewmate held for the owner with nothing running (R15, #1093), as hostd serializes it
// (testdata/crew/crew_approval_suspended_codex.json): the card on the task renders and offers only the cancel, and the
// prompt says the agent is not running and answers the held call, bound to its `action_hash`.
void main() {
  const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');
  final fx = jsonDecode(
    File('../../testdata/crew/crew_approval_suspended_codex.json')
        .readAsStringSync(),
  ) as Map<String, dynamic>;

  testWidgets('the task card names the call and says nothing runs', (t) async {
    final task = CrewmateTask.fromJson(
      (fx['task'] as Map).cast<String, dynamic>(),
    );
    expect(task.action!.known, isTrue);
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: SingleChildScrollView(
            child: TaskActionCard(
              task: task,
              device: mac,
              crewmateId: 'crewmate-working',
            ),
          ),
        ),
        [mac],
      ),
    );
    await settle(t);
    expect(find.text('Waiting for your approval to run Bash'), findsOneWidget);
    expect(find.textContaining('Nothing is running'), findsOneWidget);
    expect(find.text('Cancel task'), findsOneWidget);
    expect(find.text('Update Atlas to see this'), findsNothing);
  });

  testWidgets('the prompt says the agent is not running and Allow answers it', (
    t,
  ) async {
    final approval = CrewmatePendingApproval.fromJson(
      (fx['pending'] as Map).cast<String, dynamic>(),
    );
    expect(approval.suspended, isTrue);
    expect(approval.actionHash, fx['pending']['action_hash']);
    final answers = <ApprovalDecision>[];
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: SingleChildScrollView(
            child: CrewmateApprovalBubble(
              look: null,
              crewmateName: 'Ana',
              approval: approval,
              onAnswer: (d) async => answers.add(d),
            ),
          ),
        ),
        [mac],
      ),
    );
    await settle(t);
    expect(find.textContaining('rm build/old.log'), findsOneWidget);
    expect(
      find.textContaining('The agent is not running while this waits'),
      findsOneWidget,
    );
    await t.tap(find.text('Allow once'));
    await settle(t);
    expect(answers, hasLength(1));
    expect(answers.single.allow, isTrue);
    // The answer carries the hash of the call that was held, to a server that knows it.
    final info = HostInfo.fromJson({
      'version': '1.5.0-alpha.29',
      'caps': ['crew', 'approval_records'],
    });
    expect(approvalHashToSend(info, approval), approval.actionHash);
  });
}
