import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/permissions/crewmate_mode_control.dart';
import 'package:atlas_mobile/features/crew/chat/review_card.dart';

import 'support/demo_harness.dart';

// The review of a finished task (W4 of the crew roadmap): the task is the real Rust `Task` of a finished run
// (testdata/crew/crewmate_task_review.json, written by `crew::tests::devenv`, never by hand).
void main() {
  late Map<String, dynamic> fixture;

  setUpAll(() {
    fixture = jsonDecode(
      File('../../testdata/crew/crewmate_task_review.json').readAsStringSync(),
    ) as Map<String, dynamic>;
  });

  test(
    'CrewmateTask.fromJson reads the gate, the pull request and the files',
    () {
      final review = CrewmateTask.fromJson(fixture).review!;
      expect(review.gateExitCode, 3);
      expect(review.gatePassed, isFalse);
      expect(review.gateCommand, 'echo the-gate-says-no; exit 3');
      expect(review.prUrl, 'https://github.com/codeatlasdev/demo/pull/42');
      expect(review.filesTotal, 3);
      expect(review.additions, 3);
      expect(review.deletions, 1);
      expect(review.files.map((f) => f.path), contains('src/new.rs'));
      expect(review.captures, 2);
      expect(review.profileStatus, 'changed');
      expect(review.profileFields, ['gate']);
    },
  );

  test('a task with nothing to review has no review', () {
    final task = CrewmateTask.fromJson({
      'id': 't1',
      'ts': 0,
      'source': 'desktop',
      'prompt': 'hi',
      'state': 'done',
    });
    expect(task.review, isNull);
  });

  testWidgets(
    'the card says the gate failed with its exit code, and what changed',
    (t) async {
      final review = CrewmateTask.fromJson(fixture).review!;
      await t.pumpWidget(
        demoWrap(
          Scaffold(
            body: SingleChildScrollView(child: TaskReviewCard(review: review)),
          ),
          const [],
        ),
      );
      await settle(t);
      expect(find.text('Review'), findsOneWidget);
      expect(find.text('Gate failed (exit 3)'), findsOneWidget);
      expect(find.text('echo the-gate-says-no; exit 3'), findsOneWidget);
      expect(
        find.text('https://github.com/codeatlasdev/demo/pull/42'),
        findsOneWidget,
      );
      expect(find.text('Changes .atlas/crew.yaml (gate)'), findsOneWidget);
      expect(
        find.text(
          'It steers the next task on this repository: review that change first.',
        ),
        findsOneWidget,
      );
      expect(find.text('2 captures'), findsOneWidget);
      expect(find.textContaining('3 files changed'), findsOneWidget);
      expect(find.textContaining('src/new.rs'), findsOneWidget);
    },
  );

  testWidgets('a gate the agent never ran says so, not nothing', (t) async {
    final fixture = jsonDecode(
      File('../../testdata/crew/crewmate_task_review_gate_not_run.json')
          .readAsStringSync(),
    ) as Map<String, dynamic>;
    final review = CrewmateTask.fromJson(fixture).review!;
    expect(review.hasGate, isTrue);
    expect(review.gateRan, isFalse);
    expect(review.gatePassed, isFalse);
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: SingleChildScrollView(child: TaskReviewCard(review: review)),
        ),
        const [],
      ),
    );
    await settle(t);
    expect(find.text('Gate not run'), findsOneWidget);
    expect(find.text(review.gateCommand!), findsOneWidget);
    expect(find.textContaining('Gate failed'), findsNothing);
  });

  // #992: a task that ended while its gate ran says so, and the same task shows the result once hostd filled it in. Both
  // are the real Rust `Task` (`crew::tests::devenv`).
  testWidgets(
    'a task that ended while its gate runs says so, then the result',
    (t) async {
      CrewmateTask load(String name) => CrewmateTask.fromJson(
        jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
            as Map<String, dynamic>,
      );
      final running = load('crewmate_task_review_gate_running.json').review!;
      expect(running.gateRunning, isTrue);
      expect(running.gatePassed, isFalse);
      await t.pumpWidget(
        demoWrap(
          Scaffold(
            body: SingleChildScrollView(child: TaskReviewCard(review: running)),
          ),
          const [],
        ),
      );
      await settle(t);
      expect(find.text('Gate running'), findsOneWidget);
      expect(find.textContaining('Gate failed'), findsNothing);
      final filled = load('crewmate_task_review_gate_filled.json').review!;
      expect(filled.gateRunning, isFalse);
      expect(filled.gateExitCode, 3);
      await t.pumpWidget(
        demoWrap(
          Scaffold(
            body: SingleChildScrollView(child: TaskReviewCard(review: filled)),
          ),
          const [],
        ),
      );
      await settle(t);
      expect(find.text('Gate failed (exit 3)'), findsOneWidget);
      expect(find.text('Gate running'), findsNothing);
    },
  );

  testWidgets('a gate that ran out of memory shows the server sentence', (
    t,
  ) async {
    final review = TaskReview.fromJson({
      'files_total': 0,
      'gate': {
        'ran': true,
        'command': 'cargo clippy',
        'exit_code': 137,
        'heavy': true,
        'error':
            'the gate ran out of memory (cap 5 GiB); raise heavy_memory_max',
      },
    });
    expect(review.gatePassed, isFalse);
    await t.pumpWidget(
      demoWrap(Scaffold(body: TaskReviewCard(review: review)), const []),
    );
    await settle(t);
    expect(
      find.textContaining('the gate ran out of memory (cap 5 GiB)'),
      findsOneWidget,
    );
    expect(find.textContaining('exit 137'), findsNothing);
  });

  testWidgets('a profile with no gate has no gate line', (t) async {
    const review = TaskReview(filesTotal: 1, additions: 1);
    await t.pumpWidget(
      demoWrap(const Scaffold(body: TaskReviewCard(review: review)), const []),
    );
    await settle(t);
    expect(find.textContaining('Gate'), findsNothing);
  });

  testWidgets('a passing gate is not an error', (t) async {
    const review = TaskReview(gateCommand: 'bun run check', gateExitCode: 0);
    await t.pumpWidget(
      demoWrap(const Scaffold(body: TaskReviewCard(review: review)), const []),
    );
    await settle(t);
    expect(find.text('Gate passed'), findsOneWidget);
    expect(find.textContaining('Gate failed'), findsNothing);
  });

  testWidgets('a crewmate on an omp without --only-mcp shows the warning', (
    t,
  ) async {
    CrewmateEntry entry(Map<String, dynamic> extra) => CrewmateEntry.fromJson({
      'id': 'c1',
      'name': 'Ana',
      'role': 'r',
      'agent': 'omp',
      'approval': 'ask',
      'approval_supported': true,
      ...extra,
    });
    expect(entry({}).engineMcpNotExclusive, isFalse);
    expect(entry({}).hookTaskUnbound, isFalse);
    expect(entry({'hook_task_unbound': true}).hookTaskUnbound, isTrue);
    final warned = entry({'engine_mcp_not_exclusive': true});
    expect(warned.engineMcpNotExclusive, isTrue);
    const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');
    await t.pumpWidget(
      demoWrap(
        Scaffold(
          body: SingleChildScrollView(
            child: CrewmateModeControl(device: mac, crewmate: warned),
          ),
        ),
        [mac],
      ),
    );
    await settle(t);
    expect(find.textContaining('older than 19.4.3'), findsOneWidget);
  });
}
