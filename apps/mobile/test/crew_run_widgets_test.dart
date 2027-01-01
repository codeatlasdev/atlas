import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/features/crew/chat/tool_rows.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/run/attention_screen.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_strip.dart';

import 'support/demo_harness.dart';
import 'support/golden_frame.dart';

import 'support/fonts.dart';

// The tool rows, the attention list and the working strip as a person sees them (N2, #696), drawn from the payloads
// hostd's own serializer wrote (testdata/crew/crew_run_*.json, crew_attention_*.json), never from hand-made ones.
List<dynamic> list(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as List<dynamic>;
Map<String, dynamic> obj(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

List<ToolRow> rowsOf(String fixture) {
  var s = const RunState();
  for (final raw in list(fixture)) {
    s = s.apply(RunLine.tryParse(raw)!).state;
  }
  return s.rows;
}

Widget scaffold(Widget child, {List<Override> overrides = const []}) =>
    demoWrap(
      Scaffold(body: SingleChildScrollView(child: child)),
      const [],
      overrides: overrides,
    );

({List<AttentionItem> items, bool loading, Object? error}) attention(
  String fixture,
) {
  final readAt = DateTime.now();
  return (
    items: [
      for (final e in parseAttention(obj(fixture))!)
        (device: demoDevice, entry: e, readAt: readAt),
    ],
    loading: false,
    error: null,
  );
}

void main() {
  setUpAll(loadFonts);
  testWidgets(
    'a headless claude task shows a row per call with status and time',
    (t) async {
      await t.pumpWidget(
        scaffold(ToolRowsView(rows: rowsOf('crew_run_headless.json'))),
      );
      await settle(t);
      expect(find.text('ls missing-dir'), findsOneWidget);
      expect(find.text('ls -1'), findsOneWidget);
      expect(find.text('Bash'), findsNWidgets(2));
      expect(find.text('1.3 s'), findsNWidgets(2));
      expect(
        find.bySemanticsLabel(RegExp('^Failed, Bash, ls missing-dir')),
        findsOneWidget,
      );
      expect(
        find.bySemanticsLabel(RegExp('^Done, Bash, ls -1')),
        findsOneWidget,
      );
    },
  );

  testWidgets(
    'a terminal task shows the same rows: the failed call is marked, the silent one is done',
    (t) async {
      await t.pumpWidget(
        scaffold(ToolRowsView(rows: rowsOf('crew_run_terminal.json'))),
      );
      await settle(t);
      expect(
        find.bySemanticsLabel(RegExp('^Done, Bash, cargo test')),
        findsOneWidget,
      );
      expect(
        find.bySemanticsLabel(RegExp('^Failed, Edit, src/lib.rs')),
        findsOneWidget,
      );
    },
  );

  testWidgets('a call that has not ended is announced as running', (t) async {
    final rows = rowsOf('crew_run_headless.json').take(1).toList();
    final running = [rows.first.ended(ToolStatus.running, null)];
    await t.pumpWidget(scaffold(ToolRowsView(rows: running)));
    await t.pump();
    expect(find.bySemanticsLabel(RegExp('^Running, Bash')), findsOneWidget);
    expect(find.byType(CircularProgressIndicator), findsOneWidget);
  });

  testWidgets('a long list folds the finished calls but never a failed one', (
    t,
  ) async {
    final rows = [
      for (var i = 0; i < 20; i++)
        ToolRow(
          callId: 'c$i',
          tool: 'Bash',
          summary: 'cmd $i',
          status: i == 1 ? ToolStatus.failed : ToolStatus.ok,
          startedAt: i,
        ),
    ];
    await t.pumpWidget(scaffold(ToolRowsView(rows: rows)));
    await settle(t);
    expect(find.text('cmd 1'), findsOneWidget);
    expect(find.text('cmd 0'), findsNothing);
    expect(find.text('11 earlier'), findsOneWidget);
    await t.tap(find.text('11 earlier'));
    await t.pump();
    expect(find.text('cmd 0'), findsOneWidget);
  });

  testWidgets(
    'the attention list is oldest first with what each is and what answering means',
    (t) async {
      await t.pumpWidget(
        demoWrap(
          Scaffold(
            body: AttentionList(
              all: attention('crew_attention_mixed.json'),
              onRetry: () {},
              onOpen: (_) {},
            ),
          ),
          const [],
        ),
      );
      await settle(t);
      final pat = t.getTopLeft(find.text('Pat'));
      final gerente = t.getTopLeft(find.text('Gerente'));
      expect(pat.dy, lessThan(gerente.dy));
      expect(find.text('Wants to run Bash'), findsOneWidget);
      expect(find.text('Allow or deny'), findsOneWidget);
      expect(find.text('Needs a choice'), findsOneWidget);
      expect(find.text('Pick one option'), findsOneWidget);
      expect(find.text('Waiting 42s'), findsNWidgets(2));
    },
  );

  testWidgets('every card kind of hostd has words', (t) async {
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: AttentionList(
            all: attention('crew_attention_cards.json'),
            onRetry: () {},
            onOpen: (_) {},
          ),
        ),
        const [],
      ),
    );
    await settle(t);
    expect(
      find.text('Waiting for you'),
      findsNothing,
      reason: 'no entry fell back to the generic title',
    );
  });

  testWidgets('an empty list says so, and an error offers a retry', (t) async {
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: AttentionList(
            all: (items: const [], loading: false, error: null),
            onRetry: () {},
            onOpen: (_) {},
          ),
        ),
        const [],
      ),
    );
    await settle(t);
    expect(find.text('Nothing is waiting for you.'), findsOneWidget);
    var retried = false;
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: AttentionList(
            all: (items: const [], loading: false, error: 'boom'),
            onRetry: () => retried = true,
            onOpen: (_) {},
          ),
        ),
        const [],
      ),
    );
    await settle(t);
    await t.tap(find.text('Try again'));
    expect(retried, isTrue);
  });

  testWidgets('tapping an entry opens it', (t) async {
    AttentionItem? opened;
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: AttentionList(
            all: attention('crew_attention_mixed.json'),
            onRetry: () {},
            onOpen: (i) => opened = i,
          ),
        ),
        const [],
      ),
    );
    await settle(t);
    expect(find.byIcon(Icons.chevron_right_rounded), findsNWidgets(2));
    expect(
      t.getSemantics(find.bySemanticsLabel(RegExp('^Gerente'))),
      isSemantics(isButton: true, hasTapAction: true),
    );
    await t.tap(find.text('Gerente'));
    expect(opened?.entry.taskId, 'task-2');
    expect(opened?.entry.crewmateId, 'crewmate-2');
    await t.tap(find.text('Pat'));
    expect(opened?.entry.crewmateId, 'crewmate-1');
  });

  CrewEntry working(String name) => (
    crewmate: CrewmateEntry(
      id: 'c-$name',
      name: name,
      role: '',
      agent: 'claude',
      mode: PermissionMode.ask,
      state: 'working',
      runningTask: const CrewmateRunningTask(id: 't1', pane: 'crew:x:t1'),
    ),
    device: demoDevice,
    hostName: 'Demo',
    online: true,
  );

  testWidgets(
    'the strip counts who works and, opened, lists them; its chip counts what waits',
    (t) async {
      final a = attention('crew_attention_mixed.json');
      await t.pumpWidget(
        scaffold(
          CrewRunStrip(
            entries: [working('Pat'), working('Nami')],
            onOpen: (_) {},
          ),
          overrides: [crewAttentionAllProvider.overrideWithValue(a)],
        ),
      );
      await settle(t);
      expect(find.text('Working · 2'), findsOneWidget);
      expect(find.text('Waiting for you · 2'), findsOneWidget);
      expect(find.text('Pat'), findsNothing, reason: 'folded until opened');
      await t.tap(find.text('Working · 2'));
      await t.pump();
      expect(find.text('Pat'), findsOneWidget);
      expect(find.text('Nami'), findsOneWidget);
    },
  );

  testWidgets(
    'the strip at the largest text size keeps its chip on the screen (no overflow)',
    (t) async {
      await t.binding.setSurfaceSize(const Size(393, 852));
      t.platformDispatcher.textScaleFactorTestValue = 3.1;
      addTearDown(t.platformDispatcher.clearTextScaleFactorTestValue);
      addTearDown(() => t.binding.setSurfaceSize(null));
      await t.pumpWidget(
        scaffold(
          CrewRunStrip(entries: const [], onOpen: (_) {}),
          overrides: [
            crewAttentionAllProvider.overrideWithValue(
              attention('crew_attention_mixed.json'),
            ),
          ],
        ),
      );
      await settle(t);
      expect(find.text('Waiting for you · 2'), findsOneWidget);
      expect(t.takeException(), isNull, reason: 'a RenderFlex overflow');
    },
  );

  // #1386: with a working crewmate AND something waiting the group and the chip shared one Row, so at scale 3.0
  // the group got the 83 px the chip left and its dot, label and chevron overflowed by 150 px.
  for (final scale in [2.0, 3.0]) {
    testWidgets(
      'the Working group and the Needs you chip both fit at text scale $scale, opened or folded',
      (t) async {
        await t.binding.setSurfaceSize(const Size(393, 852));
        t.platformDispatcher.textScaleFactorTestValue = scale;
        addTearDown(t.platformDispatcher.clearTextScaleFactorTestValue);
        addTearDown(() => t.binding.setSurfaceSize(null));
        await t.pumpWidget(
          scaffold(
            CrewRunStrip(
              entries: [
                working('Pat'),
                working('A crewmate with a rather long name'),
              ],
              onOpen: (_) {},
            ),
            overrides: [
              crewAttentionAllProvider.overrideWithValue(
                attention('crew_attention_mixed.json'),
              ),
            ],
          ),
        );
        await settle(t);
        expect(find.text('Working · 2'), findsOneWidget);
        expect(find.text('Waiting for you · 2'), findsOneWidget);
        expect(t.takeException(), isNull, reason: 'a RenderFlex overflow');
        await t.tap(find.text('Working · 2'));
        await t.pump();
        expect(find.text('Pat'), findsOneWidget);
        expect(t.takeException(), isNull, reason: 'an opened row overflowed');
        // Nothing is drawn past the phone's width.
        for (final text in ['Working · 2', 'Waiting for you · 2']) {
          final box = t.getRect(find.text(text));
          expect(box.right, lessThanOrEqualTo(393), reason: text);
          expect(box.left, greaterThanOrEqualTo(0), reason: text);
        }
      },
    );
  }

  testWidgets('the strip shows nothing while nobody works and nothing waits', (
    t,
  ) async {
    await t.pumpWidget(
      scaffold(
        CrewRunStrip(entries: const [], onOpen: (_) {}),
        overrides: [
          crewAttentionAllProvider.overrideWithValue((
            items: const [],
            loading: false,
            error: null,
          )),
        ],
      ),
    );
    await settle(t);
    expect(find.textContaining('Working'), findsNothing);
    expect(find.textContaining('Waiting for you'), findsNothing);
  });

  testWidgets(
    'golden: tool rows of a headless and a terminal task, and the attention list',
    (t) async {
      await t.binding.setSurfaceSize(const Size(393, 852));
      final headless = rowsOf('crew_run_headless.json');
      final terminal = rowsOf('crew_run_terminal.json');
      final running = ToolRow(
        callId: 'r',
        tool: 'Bash',
        summary: 'cargo nextest run -p atlas-host',
        status: ToolStatus.running,
        startedAt: 0,
      );
      await t.pumpWidget(
        goldenFrame(
          ListView(
            padding: const EdgeInsets.all(16),
            children: [
              ToolRowsView(rows: [...headless, running]),
              const SizedBox(height: 12),
              ToolRowsView(rows: terminal),
              const SizedBox(height: 12),
              SizedBox(
                height: 260,
                child: AttentionList(
                  all: attention('crew_attention_mixed.json'),
                  onRetry: () {},
                  onOpen: (_) {},
                ),
              ),
            ],
          ),
        ),
      );
      await t.pump(const Duration(milliseconds: 100));
      await expectLater(
        find.byType(ListView).first,
        matchesGoldenFile('goldens/crew_tool_rows_and_attention.png'),
      );
      await t.pumpWidget(const SizedBox());
      await t.pump(const Duration(milliseconds: 100));
    },
  );
}
