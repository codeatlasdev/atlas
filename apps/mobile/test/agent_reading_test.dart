// Regression, alpha.32 on a phone: every subagent showed the main agent's prompt, a read
// that failed showed nothing at all, and two whole documents were asked for every 2 s.
import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/agents/chat/assignment_card.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';

import 'support/demo_harness.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');
const _parentPrompt = 'PARENT: fix the coupon that never expires';

Map<String, Object?> _status(String state) => {
  'state': state,
  'agent': 'omp',
  'prompt': _parentPrompt,
  'updated_at': 1000,
  'state_started_at': 1000,
};

Map<String, Script> _scripts(Script history, {String state = 'working'}) => {
  'agent_status_all': (_) => Answer({
    'panes': {'p1': _status(state)},
    'pending_approvals': <Object>[],
  }),
  'agent_tree': (_) => const Answer({'nodes': <Object>[]}),
  'agent_history': history,
};

Map<String, Object?> _items(List<String> texts) => {
  'items': [
    for (final t in texts) {'kind': 'assistant', 'text': t},
  ],
  'truncated': false,
};

Future<void> _open(
  WidgetTester t,
  ScriptedComputer pc, {
  String? sub,
  String state = 'working',
}) async {
  await t.binding.setSurfaceSize(const Size(393, 852));
  addTearDown(() => t.binding.setSurfaceSize(null));
  await t.pumpWidget(
    demoWrap(
      ChatScreen.terminal(
        device: _mac,
        paneKey: 'p1',
        initial: AgentStatus.fromJson(_status(state)),
        title: 'agent',
        sub: sub,
      ),
      const [_mac],
      transport: () => pc,
    ),
  );
  await _wait(t, 1);
}

/// [seconds] of the phone's time, frame by frame (spinners and dots never settle).
Future<void> _wait(WidgetTester t, int seconds) async {
  for (var i = 0; i < seconds * 10; i++) {
    await t.pump(const Duration(milliseconds: 100));
  }
}

Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await _wait(t, 30);
}

/// The chat's "..." menu, then one of its lines.
Future<void> _menu(WidgetTester t, String label) async {
  await t.tap(find.byIcon(Icons.more_horiz_rounded));
  await t.pump();
  await t.pump(const Duration(milliseconds: 400));
  await t.tap(find.text(label).last);
}

void main() {
  testWidgets(
    'a subagent whose transcript has not arrived never shows its parent prompt',
    (t) async {
      final pc = ScriptedComputer(_scripts((_) => Completer<Answer>().future));
      await _open(t, pc, sub: 'CartReader');
      expect(find.textContaining(_parentPrompt), findsNothing);
      expect(find.byType(ListSkeleton), findsOneWidget);
      await _close(t);
    },
  );

  testWidgets(
    'a subagent whose read failed says so and reads again on request',
    (t) async {
      var fail = true;
      final pc = ScriptedComputer(
        _scripts(
          (_) => fail
              ? const Answer.refused('the session file is gone')
              : Answer(_items(['CartReader reporting in'])),
          state: 'done',
        ),
      );
      await _open(t, pc, sub: 'CartReader', state: 'done');
      expect(find.textContaining(_parentPrompt), findsNothing);
      expect(find.text('Try again'), findsOneWidget);
      fail = false;
      await t.tap(find.text('Try again'));
      await _wait(t, 1);
      expect(
        find.text('CartReader reporting in', findRichText: true),
        findsOneWidget,
      );
      expect(find.text('Try again'), findsNothing);
      await _close(t);
    },
  );

  testWidgets('a failed refresh keeps the conversation and says it is stale', (
    t,
  ) async {
    var fail = false;
    final pc = ScriptedComputer(
      _scripts(
        (_) => fail
            ? const Answer.refused('busy')
            : Answer(_items(['the first answer'])),
      ),
    );
    await _open(t, pc);
    fail = true;
    await _wait(t, 12);
    expect(find.text('the first answer', findRichText: true), findsOneWidget);
    expect(find.text('Try again'), findsOneWidget);
    await _close(t);
  });

  testWidgets('a reply over the line limit is asked again with fewer items', (
    t,
  ) async {
    final pc = ScriptedComputer(
      _scripts(
        (args) => (args['limit'] as int) > 60
            ? Answer(_items(['x' * (1100 * 1024)]))
            : Answer(_items(['the newest answer'])),
        state: 'done',
      ),
    );
    await _open(t, pc, state: 'done');
    expect(find.text('the newest answer', findRichText: true), findsOneWidget);
    await _close(t);
  });

  testWidgets(
    'with an older hostd an unchanged session is asked for less and less often',
    (t) async {
      final pc = ScriptedComputer(_scripts((_) => Answer(_items(['same']))));
      await _open(t, pc);
      final before = pc.sent('agent_history').length;
      await _wait(t, 60);
      // Every 2 s was 30 reads of the whole document a minute.
      expect(pc.sent('agent_history').length - before, lessThanOrEqualTo(8));
      await _close(t);
    },
  );

  testWidgets(
    'with agent_sessions the phone names what it has and takes only the changes',
    (t) async {
      var rev = 'r1';
      final pc = ScriptedComputer(
        _scripts((args) {
          if (args['rev'] == rev) {
            return Answer({'unchanged': true, 'rev': rev});
          }
          if (args['rev'] == 'r1') {
            return Answer({
              'rev': rev,
              'from': 1,
              'total': 3,
              'items': [
                {'kind': 'assistant', 'text': 'two, finished'},
                {'kind': 'assistant', 'text': 'three'},
              ],
            });
          }
          return Answer({
            ..._items(['one', 'two']),
            'rev': 'r1',
            'start': 0,
            'total': 2,
          });
        }),
        caps: const ['mobile', 'agent_sessions'],
      );
      await _open(t, pc);
      final before = pc.sent('agent_history').length;
      await _wait(t, 20);
      expect(
        pc.sent('agent_history').length,
        before,
        reason: 'a push says when; 30 s is only the net',
      );
      rev = 'r2';
      pc.push({'ev': 'agent_session', 'pane': 'p1', 'rev': 'r2'});
      await _wait(t, 1);
      expect(pc.sent('agent_history').last['rev'], 'r1');
      for (final text in ['one', 'two, finished', 'three']) {
        expect(
          find.text(text, findRichText: true),
          findsOneWidget,
          reason: text,
        );
      }
      expect(find.text('two', findRichText: true), findsNothing);
      await _close(t);
    },
  );

  testWidgets('a short subagent conversation starts under the header', (
    t,
  ) async {
    final pc = ScriptedComputer(
      _scripts((_) => Answer(_items(['the only answer'])), state: 'done'),
    );
    await _open(t, pc, sub: 'CartReader', state: 'done');
    final answer = t.getTopLeft(
      find.text('the only answer', findRichText: true),
    );
    expect(answer.dy, lessThan(852 / 3), reason: 'not glued to the composer');
    await _close(t);
  });

  // Seen on the simulator: the first frame has only the prompt, and that glued the thread to the composer.
  testWidgets(
    'a short conversation of a working agent starts under the header, also on first open',
    (t) async {
      final pc = ScriptedComputer(_scripts((_) => Answer(_items(['on it']))));
      await _open(t, pc);
      final answer = t.getTopLeft(find.text('on it', findRichText: true));
      expect(answer.dy, lessThan(852 / 2));
      await _close(t);
    },
  );

  testWidgets('Android back on a subagent goes to its parent, then leaves', (
    t,
  ) async {
    final pc = ScriptedComputer(
      _scripts(
          (args) => Answer(_items(['reading ${args['sub'] ?? 'main'}'])),
          state: 'done',
        )
        ..['agent_tree'] = (_) => const Answer({
          'nodes': [
            {'id': '', 'status': 'completed', 'name': 'Fix the link'},
            {
              'id': 'Scout',
              'parent': '',
              'name': 'Scout',
              'status': 'completed',
            },
            {
              'id': 'Scout.Deep',
              'parent': 'Scout',
              'name': 'Deep',
              'status': 'completed',
            },
          ],
        }),
    );
    await _open(t, pc, sub: 'Scout.Deep', state: 'done');
    expect(find.text('from: Scout'), findsOneWidget);
    // Opened focused on the subagent: back leaves the screen. Focused from inside it, back walks up.
    await _menu(t, 'Agent hub');
    await _wait(t, 1);
    await t.tap(find.byKey(const ValueKey('hub-Scout')));
    await _wait(t, 1);
    await t.tap(find.byKey(const ValueKey('detail-open')));
    await _wait(t, 2);
    expect(find.text('from: Fix the link'), findsOneWidget);
    expect(find.text('reading Scout', findRichText: true), findsOneWidget);
    await t.binding.handlePopRoute();
    await _wait(t, 1);
    expect(find.text('reading main', findRichText: true), findsOneWidget);
    await _close(t);
  });

  test('a folded assignment says its first sentence without marks', () {
    expect(
      assignmentSummary(
        '# Target\n\n```sh\nbun test\n```\n- The **person** who [sends](x) is `Ana`. She is new.\n',
      ),
      'The person who sends is Ana.',
    );
    expect(assignmentSummary('## Only a heading'), 'Only a heading');
    expect(
      assignmentSummary('Keep snake_case and a * b as they are'),
      'Keep snake_case and a * b as they are',
    );
  });

  testWidgets('Send pressed twice while the link is coming back sends once', (
    t,
  ) async {
    ScriptedComputer computer() => ScriptedComputer(
      _scripts((_) => Answer(_items(['done'])), state: 'done')
        ..['agent_send'] = (_) => const Answer(<String, Object?>{}),
    );
    final first = computer(), second = computer();
    final redial = Completer<Transport>();
    var dials = 0;
    await t.binding.setSurfaceSize(const Size(393, 852));
    addTearDown(() => t.binding.setSurfaceSize(null));
    await t.pumpWidget(
      ProviderScope(
        overrides: [
          macStorageProvider.overrideWithValue(DemoStorage(const [_mac])),
          transportFactoryProvider.overrideWithValue(
            (_, _) async => dials++ == 0 ? first : await redial.future,
          ),
        ],
        child: MaterialApp(
          theme: atlasTheme(),
          home: ChatScreen.terminal(
            device: _mac,
            paneKey: 'p1',
            initial: AgentStatus.fromJson(_status('done')),
            title: 'agent',
          ),
        ),
      ),
    );
    await _wait(t, 1);
    await t.enterText(find.byType(TextField), 'go on');
    await first.close();
    // Past the reconnect delay: the new dial is under way and has not answered.
    await _wait(t, 2);
    // Twice before the next frame: the button leaves with the words.
    await t.tap(find.byTooltip('Send message'));
    await t.tap(find.byTooltip('Send message'), warnIfMissed: false);
    redial.complete(second);
    await _wait(t, 2);
    expect([
      ...first.sent('agent_send'),
      ...second.sent('agent_send'),
    ], hasLength(1));
    await _close(t);
  });

  // Seen against a real hostd: the older messages were read and never drawn, because a reader away from
  // the end keeps the thread as they left it, and the button is at the very top.
  testWidgets('older messages show up where the reader asked for them', (
    t,
  ) async {
    final pc = ScriptedComputer(
      _scripts(
        (args) => Answer({
          ..._items([
            for (var i = 0; i < 40; i++)
              args.containsKey('before') ? 'earlier $i' : 'newer $i',
          ]),
          'rev': 'r1',
          'start': args.containsKey('before') ? 0 : 40,
          'total': 80,
        }),
        state: 'done',
      ),
      caps: const ['mobile', 'agent_sessions'],
    );
    await _open(t, pc, state: 'done');
    Future<void> up() async {
      await t.fling(find.byType(ListView), const Offset(0, 600), 4000);
      await _wait(t, 2);
    }

    // No tap: nearing the oldest message held reads the ones before it.
    for (
      var i = 0;
      i < 20 && pc.sent('agent_history').every((a) => !a.containsKey('before'));
      i++
    ) {
      await up();
    }
    await _wait(t, 1);
    for (var i = 0; i < 3; i++) {
      await up();
    }
    expect(find.textContaining('earlier ', findRichText: true), findsWidgets);
    expect(find.text('New activity'), findsNothing);
    await _close(t);
  });
}
