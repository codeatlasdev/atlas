// Approval records (#688) on the phone: the hash of the call goes with an answer only to a server that reports it
// (`info.caps` has `approval_records`), and the card in the "needs you" list says which policy rule held the call and
// that it is a call a restart interrupted, like the prompt bubble in the chat does.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/list/needs_you_card.dart';

import 'support/demo_harness.dart';

const _mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');
const _hash = '0123456789abcdef0123456789abcdef';

CrewmatePendingApproval _approval(Map<String, dynamic> extra) =>
    CrewmatePendingApproval.fromJson({
      'req': 'r1',
      'pane_key': 'crew:c1:t1',
      'tool_name': 'Bash',
      'tool_input': {'command': 'make migrate'},
      'action_hash': _hash,
      ...extra,
    });

void main() {
  group('the hash of the call goes only to a server that knows it', () {
    test('a server with the capability gets it, an older one and an unknown one do not', () {
      final a = _approval({});
      expect(a.actionHash, _hash);
      final newer = HostInfo.fromJson({
        'version': '1.5.0-alpha.29',
        'caps': ['crew', 'approval_records'],
      });
      final older = HostInfo.fromJson({
        'version': '1.5.0-alpha.28',
        'caps': ['crew', 'crew_policy'],
      });
      expect(newer.hasApprovalRecords, isTrue);
      expect(approvalHashToSend(newer, a), _hash);
      expect(older.hasApprovalRecords, isFalse);
      expect(approvalHashToSend(older, a), isNull);
      expect(approvalHashToSend(null, a), isNull);
      // A prompt that carries none (a terminal agent's) sends none.
      expect(
        approvalHashToSend(newer, _approval({'action_hash': null})),
        isNull,
      );
    });
  });

  group('the needs-you card says why a call is held', () {
    Future<void> pump(WidgetTester t, Map<String, dynamic> approval) async {
      final entry = CrewmateEntry.fromJson({
        'id': 'c1',
        'name': 'Ana',
        'role': 'r',
        'agent': 'claude',
        'approval': 'ask',
        'state': 'idle',
        'pending_approval': approval,
      });
      final CrewEntry e = (
        crewmate: entry,
        device: _mac,
        hostName: 'demo',
        online: true,
      );
      await t.pumpWidget(
        demoWrap(
          Scaffold(
            body: SingleChildScrollView(
              child: NeedsYouCard(
                entry: e,
                onAnswer: (_) async {},
                onAnswerTask: (_) {},
                onTap: () {},
              ),
            ),
          ),
          [_mac],
        ),
      );
      await settle(t);
    }

    testWidgets(
      'the policy rule that held it, and a call asked again after a restart',
      (t) async {
        await pump(t, {
          'req': 'r1',
          'pane_key': 'crew:c1:t1',
          'tool_name': 'Bash',
          'tool_input': {'command': 'make migrate'},
          'rule': {
            'id': 'ask-migrate',
            'label': 'ask first',
            'reason': 'x',
            'scope': 'crew',
          },
          'reasked_after_restart': true,
        });
        expect(find.text('Held by policy rule ask-migrate.'), findsOneWidget);
        expect(
          find.textContaining('Asked again after a restart'),
          findsOneWidget,
        );
      },
    );

    testWidgets('a plain prompt has neither note', (t) async {
      await pump(t, {
        'req': 'r1',
        'pane_key': 'crew:c1:t1',
        'tool_name': 'Bash',
        'tool_input': {'command': 'ls'},
      });
      expect(find.textContaining('Held by policy rule'), findsNothing);
      expect(find.textContaining('Asked again after a restart'), findsNothing);
    });
  });
}
