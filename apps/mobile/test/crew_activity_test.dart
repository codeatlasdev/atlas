import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_chat_screen.dart';
import 'package:atlas_mobile/features/crew/chat/working_row.dart';
import 'package:atlas_mobile/features/crew/run/run_pictures.dart';
import 'package:atlas_mobile/features/crew/run/run_view.dart';

import 'support/crew_activity_server.dart';
import 'support/demo_harness.dart';

// The crew chat on a server that says what it is doing: hostd's own fixtures (testdata/crew/chat_run_events.json and
// chat_run_pictures.json), folded and drawn as the person sees them.
List<dynamic> events(String name) =>
    (jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
            as Map)['events']
        as List<dynamic>;

RunState fold(List<dynamic> lines) {
  var s = const RunState();
  for (final raw in lines) {
    final out = s.apply(RunLine.tryParse(raw)!);
    expect(out.gap, isFalse);
    s = out.state;
  }
  return s;
}

void main() {
  final chat = events('chat_run_events.json');
  final pictures = events('chat_run_pictures.json');

  group('the fold of hostd\'s events', () {
    test('messages, the helper with its call, and what happened are read', () {
      final s = fold(chat);
      expect(s.rich, isTrue);
      expect(s.items.whereType<MessageItem>().map((m) => (m.text, m.last)), [
        ('I will ask a helper.', false),
        ('done', true),
      ]);
      final child = s.items.whereType<ChildItem>().single;
      expect((child.state, child.title), ('done', 'Read the file'));
      expect(s.rows.last.parent, child.id);
      expect(s.items.whereType<NoticeItem>().single.code, 'compaction');
      expect(s.compacting, isNull);
      expect(s.retry, isNull, reason: 'the engine moved on');
      expect(s.context?.used, 67);
    });

    test('a finished turn folds, keeps the words, and has no live row', () {
      final v = viewRun(fold(chat), TurnState.done);
      expect(v.live, isNull);
      expect(v.blocks.whereType<MessageBlock>().map((b) => b.message.text), [
        'I will ask a helper.',
      ], reason: 'the answer is the task reply, drawn under the run');
      final helper = v.blocks.whereType<ChildBlock>().single;
      expect(helper.calls.single.summary, 'cat a.txt');
      expect(
        v.blocks.whereType<FoldBlock>(),
        isEmpty,
        reason: 'the only call that is not the helper\'s is the helper',
      );
    });

    test('while it runs there is exactly one live row, by priority', () {
      // Retrying, then thinking, then the helper's call.
      Live at(int n) =>
          viewRun(fold(chat.sublist(0, n)), TurnState.running).live!;
      expect(at(2).kind, LiveKind.retrying);
      expect(at(3).kind, LiveKind.thinking);
      expect(at(8).kind, LiveKind.child, reason: 'its call is on its own line');
      expect(at(12).kind, LiveKind.compacting);
      expect(at(13).kind, LiveKind.working);
      final v = viewRun(fold(chat.sublist(0, 8)), TurnState.running);
      expect(v.blocks.whereType<ChildBlock>().single.now?.summary, 'cat a.txt');
    });

    test('a turn that failed with a call open says it was cut', () {
      final s = fold(events('chat_run_events.json').sublist(0, 8));
      final v = viewRun(s, TurnState.failed);
      expect(v.blocks.whereType<CutBlock>(), hasLength(1));
      expect(v.unfinished, contains('toolu_sub_0'));
      expect(v.live, isNull);
    });

    test(
      'pictures: the capture and the engine one, only one has a thumbnail',
      () {
        final s = fold(pictures);
        final shots = s.items.whereType<PictureItem>().toList();
        expect(shots.map((p) => (p.origin, p.hasThumb, p.target)), [
          ('browser', false, null),
          ('read', true, 'docs/cart.png'),
        ]);
        // On stage: what nothing came after. The engine's belongs to a call that is over.
        final live = viewRun(s, TurnState.running);
        expect(
          live.blocks.whereType<StageBlock>().single.pictures.single.origin,
          'browser',
        );
        final done = viewRun(s, TurnState.done);
        expect(done.blocks.whereType<StageBlock>(), isEmpty);
        expect(
          done.blocks.whereType<StripBlock>().expand((b) => b.pictures),
          hasLength(2),
          reason: 'folded never means gone',
        );
      },
    );

    test('a server without the new events is not drawn the new way', () {
      var s = const RunState();
      final old = jsonDecode(
        File('../../testdata/crew/crew_run_headless.json').readAsStringSync(),
      ) as List<dynamic>;
      for (final raw in old) {
        final line = Map<String, dynamic>.of(raw as Map<String, dynamic>);
        final event = Map<String, dynamic>.of(
          line['event'] as Map<String, dynamic>,
        )..remove('verb');
        if (event['type'] == 'context') event['type'] = 'something_newer';
        line['event'] = event;
        s = s.apply(RunLine.tryParse(line)!).state;
      }
      expect(s.rich, isFalse);
      expect(s.rows, hasLength(2));
    });

    test('what came after the person left is counted', () {
      final left = fold(chat.sublist(0, 6)).seq;
      expect(fold(chat).since(left), (steps: 2, pictures: 0));
      expect(fold(pictures).since(1), (steps: 0, pictures: 2));
    });
  });

  CrewmateTask task(String state) => CrewmateTask(
    id: 't1',
    ts: 1700000000,
    source: 'mobile',
    prompt: 'do it',
    state: state,
    startedAt: 1700000000,
    finishedAt: state == 'running' ? null : 1700000240,
    result: state == 'done' ? 'done' : null,
  );

  Future<CrewActivityServer> show(
    WidgetTester t,
    List<dynamic> lines, {
    String state = 'running',
    Map<String, List<int>> files = const {},
  }) async {
    final server = CrewActivityServer(lines, files: files);
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: SingleChildScrollView(child: ActivityHost(task: task(state))),
        ),
        const [],
        transport: () => server,
      ),
    );
    await settle(t);
    return server;
  }

  test('folded: the fold first with the helper in it, then what failed', () {
    var seq = 0;
    Map<String, dynamic> ev(Map<String, dynamic> e) => {
      'task_id': 't1',
      'seq': ++seq,
      'ts': 1,
      'event': e,
    };
    List<Map<String, dynamic>> call(String id, bool ok) => [
      ev({'type': 'tool_started', 'call_id': id, 'tool': id, 'verb': 'run'}),
      ev({'type': 'tool_ended', 'call_id': id, 'tool': id, 'ok': ok}),
    ];
    final v = viewRun(
      fold([
        ...call('a', true),
        ...call('b', false),
        ev({
          'type': 'child',
          'id': 'k',
          'kind': 'subagent',
          'name': 'r',
          'state': 'done',
        }),
        ...call('c', true),
      ]),
      TurnState.done,
    );
    expect(v.blocks.map((b) => b.runtimeType), [FoldBlock, StepsBlock]);
    final f = v.blocks.first as FoldBlock;
    expect(f.steps, 2);
    expect(f.blocks.whereType<ChildBlock>(), hasLength(1));
    expect((v.blocks.last as StepsBlock).calls.single.callId, 'b');
  });

  testWidgets('the helper has one line saying what it does now', (t) async {
    await show(t, chat.sublist(0, 8));
    expect(
      find.textContaining('general-purpose · Running cat a.txt'),
      findsOneWidget,
    );
    expect(find.textContaining('Waiting for a helper'), findsOneWidget);
    expect(find.textContaining('Working for '), findsOneWidget);
  });

  testWidgets('a settled turn draws nothing that moves', (t) async {
    await show(t, chat, state: 'done');
    await t.pumpAndSettle();
    expect(t.binding.hasScheduledFrame, isFalse);
    expect(t.binding.transientCallbackCount, 0);
    expect(find.textContaining('Worked for 4m'), findsOneWidget);
    expect(find.text('Conversation compacted'), findsOneWidget);
    expect(find.text('I will ask a helper.'), findsOneWidget);
  });

  testWidgets('a picture box keeps to 40% of the screen, thumbnail first', (
    t,
  ) async {
    final server = await show(t, pictures);
    final box = t.getSize(find.byType(PictureThumb).first);
    expect(box.height, lessThanOrEqualTo(600 * .4));
    final asked = server.asked.toSet();
    expect(asked.where((n) => n.endsWith('.thumb')), hasLength(1));
    expect(
      asked.where((n) => n == pictures.last['event']['name']),
      isEmpty,
      reason: 'the whole file only when opened',
    );
  });

  testWidgets('opened, it swipes between pictures and a swipe down closes', (
    t,
  ) async {
    final png = base64.decode(onePixelPng);
    final server = await show(t, pictures, files: {'cart-desktop.png': png});
    await t.tap(find.byType(PictureThumb).first);
    await t.pumpAndSettle();
    expect(find.byType(PictureViewer), findsOneWidget);
    expect(find.textContaining(' of 2'), findsOneWidget);
    expect(server.asked, contains(pictures.last['event']['name']));
    await t.drag(find.byType(PageView), const Offset(0, 300));
    await t.pumpAndSettle();
    expect(find.byType(PictureViewer), findsNothing);
  });

  testWidgets('a chat left and opened again says what happened meanwhile', (
    t,
  ) async {
    final lines = [...chat.sublist(0, 6)];
    final server = CrewActivityServer(
      lines,
      task: {
        'id': 't1',
        'ts': 1700000000,
        'source': 'mobile',
        'prompt': 'do it',
        'state': 'running',
        'started_at': 1700000000,
      },
    );
    final nav = GlobalKey<NavigatorState>();
    await t.pumpWidget(
      demoWrap(
        Navigator(
          key: nav,
          onGenerateRoute: (_) =>
              MaterialPageRoute<void>(builder: (_) => const SizedBox()),
        ),
        const [],
        transport: () => server,
      ),
    );
    Future<void> open() async {
      unawaited(
        nav.currentState!.push(
          MaterialPageRoute<void>(
            builder: (_) =>
                const CrewmateChatScreen(device: demoDevice, crewmateId: 'c1'),
          ),
        ),
      );
      await settle(t);
    }

    await open();
    expect(find.textContaining('While you were away'), findsNothing);
    // One live row: the run's own, not the working row above the composer too.
    expect(find.byType(CrewmateWorkingRow), findsNothing);
    nav.currentState!.pop();
    await settle(t);
    lines.addAll(chat.sublist(6, 9));
    await open();
    expect(find.text('While you were away: 2 steps'), findsOneWidget);
    expect(t.takeException(), isNull);
  });

  testWidgets('a turn cut by a failure names what did not finish', (t) async {
    await show(t, chat.sublist(0, 8), state: 'failed');
    expect(find.textContaining('Result unknown'), findsOneWidget);
    expect(find.text('This turn was cut before it finished'), findsOneWidget);
  });

  testWidgets('a picture that cannot be drawn says why', (t) async {
    final lines = jsonDecode(jsonEncode(pictures)) as List<dynamic>;
    lines[1]['event']['state'] = 'too_big';
    await show(t, lines);
    expect(find.text('Too big to show'), findsOneWidget);
  });

  testWidgets('a phone without the scope is told so', (t) async {
    final server = CrewActivityServer(pictures)..refuse = 'device.forbidden';
    await t.pumpWidget(
      demoWrap(
        Scaffold(body: ActivityHost(task: task('running'))),
        const [],
        transport: () => server,
      ),
    );
    await settle(t);
    expect(find.text('This phone cannot see this picture'), findsWidgets);
  });

  /// The viewer over the two pictures of the fixture, opened on the first.
  Future<void> openFirst(WidgetTester t) async {
    await show(
      t,
      pictures,
      files: {'cart-desktop.png': base64.decode(onePixelPng)},
    );
    await t.tap(find.byType(PictureThumb).first);
    await t.pumpAndSettle();
  }

  String position(WidgetTester t) =>
      t.widget<Text>(find.textContaining(' of 2')).data!;

  testWidgets('a swipe sideways goes to the next picture and back', (t) async {
    await openFirst(t);
    final first = position(t);
    final away = Offset(first.startsWith('1') ? -400 : 400, 0);
    await t.fling(find.byType(PageView), away, 1000);
    await t.pumpAndSettle();
    expect(position(t), isNot(first));
    await t.fling(find.byType(PageView), -away, 1000);
    await t.pumpAndSettle();
    expect(position(t), first);
  });

  testWidgets('a pinch zooms between fit and 8 times', (t) async {
    await openFirst(t);
    Future<double> pinch(double from, double to) async {
      final c = t.getCenter(find.byType(PageView));
      final a = await t.startGesture(c - Offset(from, 0), pointer: 7);
      final b = await t.startGesture(c + Offset(from, 0), pointer: 8);
      for (var i = 1; i <= 8; i++) {
        final d = from + (to - from) * i / 8;
        await a.moveTo(c - Offset(d, 0));
        await b.moveTo(c + Offset(d, 0));
        await t.pump(const Duration(milliseconds: 16));
      }
      await a.up();
      await b.up();
      await t.pumpAndSettle();
      return t
          .widgetList<InteractiveViewer>(find.byType(InteractiveViewer))
          .map((v) => v.transformationController?.value.getMaxScaleOnAxis())
          .nonNulls
          .single;
    }

    expect(await pinch(10, 390), closeTo(8, .01));
    // Zoomed, a finger moves the picture: a swipe down no longer closes.
    await t.drag(find.byType(PageView), const Offset(0, 300));
    await t.pumpAndSettle();
    expect(find.byType(PictureViewer), findsOneWidget);
    expect(await pinch(390, 5), closeTo(1, .01));
  });

  testWidgets('a full file hostd dropped says so and keeps the thumbnail', (
    t,
  ) async {
    final server = await show(t, pictures);
    server.gone.add(pictures.last['event']['name'] as String);
    // The engine's picture is the one in the strip: it has a thumbnail.
    await t.tap(
      find.descendant(
        of: find.byType(PictureStrip),
        matching: find.byType(PictureThumb),
      ),
    );
    await t.pumpAndSettle();
    expect(find.text('Removed to save space'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(PictureViewer),
        matching: find.byType(Image),
      ),
      findsOneWidget,
    );
  });

  testWidgets('a thumbnail that did not load says so and loads when tapped', (
    t,
  ) async {
    final server = CrewActivityServer(pictures)..gone.add('cart-desktop.png');
    await t.pumpWidget(
      demoWrap(
        Scaffold(body: ActivityHost(task: task('running'))),
        const [],
        transport: () => server,
      ),
    );
    await settle(t);
    const failed = 'Could not load. Tap to retry.';
    expect(find.text(failed), findsOneWidget);
    server.gone.clear();
    await t.tap(find.text(failed));
    await settle(t);
    expect(find.text(failed), findsNothing);
    expect(server.asked.where((n) => n == 'cart-desktop.png'), hasLength(2));
  });

  testWidgets('with reduced motion nothing is animated', (t) async {
    t.platformDispatcher.accessibilityFeaturesTestValue =
        const FakeAccessibilityFeatures(disableAnimations: true);
    addTearDown(t.platformDispatcher.clearAccessibilityFeaturesTestValue);
    await openFirst(t);
    expect(find.byType(AnimatedSize), findsNothing);
    await t.tap(find.byTooltip('Close'));
    // Two frames with no time passing and the view is gone.
    await t.pump();
    await t.pump();
    expect(find.byType(PictureViewer), findsNothing);
  });

  testWidgets('each call that runs has its clock, and a caption says what', (
    t,
  ) async {
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    var seq = 0;
    Map<String, dynamic> ev(Map<String, dynamic> e) => {
      'crewmate_id': 'c1',
      'task_id': 't1',
      'seq': ++seq,
      'ts': now - 20,
      'event': e,
    };
    await show(t, [
      for (final (id, verb, summary) in [
        ('a', 'browse', '/cart'),
        ('b', 'run', 'bun run lint'),
      ])
        ev({
          'type': 'tool_started',
          'call_id': id,
          'tool': id,
          'summary': summary,
          'verb': verb,
        }),
      ev({
        'type': 'picture',
        'name': 'p',
        'hash': 'p',
        'bytes': 1,
        'origin': 'browser',
        'target': 'http://localhost/cart',
        'call_id': 'a',
      }),
    ]);
    expect(find.textContaining(RegExp(r'lint · \d+s$')), findsOneWidget);
    expect(find.textContaining(RegExp(r'/cart · \d+s$')), findsOneWidget);
    expect(
      find.textContaining(RegExp(r'^Testing in the browser · /cart · \d+:')),
      findsOneWidget,
    );
  });
}
