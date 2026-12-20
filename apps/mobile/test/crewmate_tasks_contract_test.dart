import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart' show Locale;
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

final _en = lookupAppLocalizations(const Locale('en'));

// Contract: CrewmateTask parses title/preparing/tz, CrewmateStep parses group,
// and TaskAction parses add_trigger kind from the real Rust crewmate_tasks fixture.
// Incident: new fields absent from mobile model; ChatBoard needed them for live steps.
// Regenerate fixture: UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_tasks_json_contract

void main() {
  late List<dynamic> tasks;

  setUpAll(() {
    final raw = File('../../testdata/crew/crewmate_tasks.json')
        .readAsStringSync();
    final fixture = jsonDecode(raw) as Map<String, dynamic>;
    tasks = fixture['tasks'] as List<dynamic>;
  });

  group('CrewmateTask.fromJson — real Rust crewmate_tasks payload', () {
    // ── done task: ts fields are unix seconds ─────────────────────────────────
    test('done task: ts fields are unix seconds', () {
      final raw = tasks.firstWhere(
        (t) => (t as Map)['state'] == 'done',
      ) as Map<String, dynamic>;
      final task = CrewmateTask.fromJson(raw);

      expect(task.id, 'task-done');
      expect(task.state, 'done');
      expect(task.ts, greaterThan(1_000_000_000));
      expect(task.ts, lessThan(20_000_000_000));
      expect(task.startedAt, isNotNull);
      expect(task.finishedAt, isNotNull);
      expect(task.result, 'LGTM');
    });

    // ── running task: new fields title/preparing/tz ───────────────────────────
    test('running task: title, preparing, tz fields parse', () {
      // Incident: title/preparing/tz were absent from CrewmateTask; chat showed no
      // agent title and no "Downloading" indicator for large repos.
      final raw = tasks.firstWhere(
        (t) => (t as Map)['state'] == 'running',
      ) as Map<String, dynamic>;
      final task = CrewmateTask.fromJson(raw);

      expect(task.id, 'task-running');
      expect(task.state, 'running');
      expect(
        task.title,
        'Writing unit tests for store',
        reason: 'title field must parse from Rust Task.title',
      );
      expect(
        task.preparing,
        'codeatlasdev/ui',
        reason: 'preparing field must parse from Rust Task.preparing',
      );
      expect(
        task.tz,
        'America/Sao_Paulo',
        reason: 'tz field must parse from Rust Task.tz',
      );
    });

    // ── running task: step.group parses ──────────────────────────────────────
    test('running task: step.group field parses', () {
      // Incident: CrewmateStep.group was absent; chat could not group steps by title.
      final raw = tasks.firstWhere(
        (t) => (t as Map)['state'] == 'running',
      ) as Map<String, dynamic>;
      final task = CrewmateTask.fromJson(raw);

      expect(task.steps, hasLength(2));
      final plain = task.steps.firstWhere((s) => s.group == null);
      expect(plain.text, 'Reading files');
      expect(plain.group, isNull);

      final grouped = task.steps.firstWhere((s) => s.group != null);
      expect(grouped.text, 'Writing tests');
      expect(grouped.group, 'Test suite');
    });

    // ── running task: add_trigger action parses ───────────────────────────────
    test('running task: add_trigger action parses with triggerKind', () {
      // Incident: TaskAction had no triggerKind getter; add_trigger proposals
      // could not be rendered in the chat.
      final raw = tasks.firstWhere(
        (t) => (t as Map)['state'] == 'running',
      ) as Map<String, dynamic>;
      final task = CrewmateTask.fromJson(raw);

      expect(task.action, isNotNull);
      expect(task.action!.kind, 'add_trigger');
      expect(task.action!.reason, 'You asked for a daily review');

      final tk = task.action!.triggerKind;
      expect(tk, isNotNull);
      expect(tk, isA<ScheduleTrigger>());
      expect((tk as ScheduleTrigger).cron, '0 9 * * 1-5');

      expect(task.action!.triggerPrompt, 'Review open PRs');
    });

    // ── queued task waiting for a slot: waiting_for parses ────────────────────
    test('queued task waiting for a slot: waiting_for parses and labels', () {
      // Incident #296: hostd marks a task waiting for a server-wide agent slot
      // ("server busy"); the app showed a bare "Queued", so a full server looked
      // like a normal queue.
      final raw = tasks.firstWhere(
        (t) => (t as Map)['state'] == 'queued',
      ) as Map<String, dynamic>;
      final task = CrewmateTask.fromJson(raw);

      expect(task.id, 'task-busy');
      expect(
        task.waitingFor,
        'server busy',
        reason: 'waiting_for must parse from Rust Task.waiting_for',
      );
      expect(task.queuedLabel(_en), 'Queued · server busy');
    });

    // ── CrewmateTask missing optional fields: defaults gracefully ─────────────────
    test('CrewmateTask with no new fields uses null defaults', () {
      final j = <String, dynamic>{
        'id': 'x',
        'ts': 1700000000,
        'source': 'desktop',
        'prompt': 'test',
        'state': 'queued',
      };
      final t = CrewmateTask.fromJson(j);
      expect(t.title, isNull);
      expect(t.preparing, isNull);
      expect(t.waitingFor, isNull);
      expect(
        t.queuedLabel(_en),
        'Queued',
        reason: 'a plain queue stays "Queued"',
      );
      expect(t.tz, isNull);
      expect(t.steps, isEmpty);
      expect(t.action, isNull);
    });
  });
}
