import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/chat/action/choose_action.dart';
import 'package:atlas_mobile/features/crew/chat/action_card.dart';
import 'package:atlas_mobile/features/crew/chat/approval_bubble.dart';

import 'support/demo_harness.dart' as demo;
import 'support/layout_harness.dart';

// #842: every conversational choice card ends with "Other…", added by the app: it opens a field, picking it sends
// nothing, an empty answer cannot be sent, and the typed text is the answer. (The `ask_user` card is covered in
// crew_ask_card_test.dart; permission and decision cards never get it.)

const _action = TaskAction(
  kind: 'choose',
  data: {
    'kind': 'choose',
    'question': 'Como seguimos com os domínios?',
    'options': ['Registrar agora', 'Esperar o cliente'],
  },
);

Future<List<String>> _pump(WidgetTester t, {bool busy = false}) async {
  final picked = <String>[];
  await t.pumpWidget(
    appAround(
      Scaffold(
        body: SingleChildScrollView(
          child: ChooseAction(
            action: _action,
            busy: busy,
            onPick: picked.add,
            onCancel: () {},
          ),
        ),
      ),
    ),
  );
  await settle(t);
  return picked;
}

void main() {
  testWidgets(
    'Other… comes after the agent\'s options and sends nothing by itself',
    (t) async {
      final picked = await _pump(t);
      expect(find.text('Registrar agora'), findsOneWidget);
      expect(find.text('Esperar o cliente'), findsOneWidget);
      expect(find.text('C'), findsOneWidget);
      expect(find.text('Other…'), findsOneWidget);
      expect(find.byType(TextField), findsNothing);
      await t.tap(find.text('Other…'));
      await settle(t);
      expect(find.byType(TextField), findsOneWidget);
      expect(picked, isEmpty);
    },
  );

  testWidgets(
    'an empty or blank answer is not sent; the typed text is, trimmed',
    (t) async {
      final picked = await _pump(t);
      await t.tap(find.text('Other…'));
      await settle(t);
      await t.tap(find.text('Send'));
      await settle(t);
      await t.enterText(find.byType(TextField), '   ');
      await t.pump();
      await t.tap(find.text('Send'));
      await t.testTextInput.receiveAction(TextInputAction.done);
      await settle(t);
      expect(picked, isEmpty);
      await t.enterText(find.byType(TextField), '  Registrar no Cloudflare ');
      await t.pump();
      await t.tap(find.text('Send'));
      await settle(t);
      expect(picked, ['Registrar no Cloudflare']);
    },
  );

  testWidgets('the keyboard action sends the typed text', (t) async {
    final picked = await _pump(t);
    await t.tap(find.text('Other…'));
    await settle(t);
    await t.enterText(find.byType(TextField), 'outra');
    await t.pump();
    await t.testTextInput.receiveAction(TextInputAction.done);
    await settle(t);
    expect(picked, ['outra']);
  });

  testWidgets('a suggested option can still be picked with the field open', (
    t,
  ) async {
    final picked = await _pump(t);
    await t.tap(find.text('Other…'));
    await settle(t);
    await t.enterText(find.byType(TextField), 'half typed');
    await t.pump();
    await t.tap(find.text('Esperar o cliente'));
    await settle(t);
    expect(picked, ['Esperar o cliente']);
  });

  testWidgets('Escape closes the field and focus returns to Other…', (t) async {
    final picked = await _pump(t);
    await t.tap(find.text('Other…'));
    await settle(t);
    await t.enterText(find.byType(TextField), 'draft');
    await t.pump();
    await t.sendKeyEvent(LogicalKeyboardKey.escape);
    await settle(t);
    expect(find.byType(TextField), findsNothing);
    expect(picked, isEmpty);
    // Focus is back on Other…: Enter on it opens the field again, with the draft gone.
    await t.sendKeyEvent(LogicalKeyboardKey.enter);
    await settle(t);
    expect(find.byType(TextField), findsOneWidget);
    expect(t.widget<TextField>(find.byType(TextField)).controller!.text, '');
  });

  testWidgets('Other… is a button a screen reader and a keyboard can reach', (
    t,
  ) async {
    final h = t.ensureSemantics();
    await _pump(t);
    expect(
      t.getSemantics(find.widgetWithText(OutlinedButton, 'Other…')),
      matchesSemantics(
        label: 'C\nOther…',
        isButton: true,
        isEnabled: true,
        isFocusable: true,
        hasTapAction: true,
        hasFocusAction: true,
        hasEnabledState: true,
      ),
    );
    h.dispose();
  });

  testWidgets('while an answer is being sent, Other… cannot be used', (
    t,
  ) async {
    final picked = await _pump(t, busy: true);
    await t.tap(find.text('Other…'), warnIfMissed: false);
    await settle(t);
    expect(find.byType(TextField), findsNothing);
    expect(picked, isEmpty);
  });

  group('cards that are not a conversational choice get no Other…', () {
    const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

    testWidgets('a permission prompt carries Allow/Deny only', (t) async {
      await t.pumpWidget(
        appAround(
          Scaffold(
            body: SingleChildScrollView(
              child: CrewmateApprovalBubble(
                look: null,
                approval: const CrewmatePendingApproval(
                  req: 'r1',
                  toolName: 'Bash',
                  toolInput: {'command': 'rm -rf build'},
                  paneKey: 'crew:crewmate-1:task-1',
                ),
                crewmateName: 'Ana',
                onAnswer: (_) async {},
              ),
            ),
          ),
        ),
      );
      await settle(t);
      expect(find.text('Deny'), findsWidgets);
      expect(find.textContaining('Other'), findsNothing);
      expect(find.byType(TextField), findsNothing);
    });

    for (final action in <Map<String, dynamic>>[
      {
        'kind': 'refused',
        'reasons': ['removes 1 assertion'],
      },
      {'kind': 'prove_ui', 'reason': 'attached 1 of 2 captures'},
      {'kind': 'sign_in_engine', 'engine': 'omp'},
      {'kind': 'connect_github', 'reason': 'needs the repo'},
    ]) {
      testWidgets('a ${action['kind']} action card has no Other…', (t) async {
        final task = CrewmateTask.fromJson({
          'id': 'task-1',
          'prompt': 'p',
          'state': 'waiting_action',
          'source': 'mobile',
          'action': action,
        });
        await t.pumpWidget(
          demo.demoWrap(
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
        expect(find.textContaining('Other'), findsNothing);
      });
    }

    testWidgets('a choose action card does have it (the control)', (t) async {
      final task = CrewmateTask.fromJson({
        'id': 'task-1',
        'prompt': 'p',
        'state': 'waiting_action',
        'source': 'mobile',
        'action': {
          'kind': 'choose',
          'question': 'Which?',
          'options': ['A', 'B'],
        },
      });
      await t.pumpWidget(
        demo.demoWrap(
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
      expect(find.text('Other…'), findsOneWidget);
    });
  });
}
