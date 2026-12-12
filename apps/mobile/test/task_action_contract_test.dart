import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';

void main() {
  group('TaskAction contract', () {
    late List<dynamic> fixture;

    setUpAll(() {
      final f = File('../../testdata/crew/task_actions.json');
      fixture = jsonDecode(f.readAsStringSync()) as List;
    });

    test('connect_github parses correctly', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'connect_github',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.kind, 'connect_github');
      expect(a.reason, 'to clone owner/repo');
    });

    test('provide_secret parses correctly', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'provide_secret',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.kind, 'provide_secret');
      expect(a.name, 'API_KEY');
      expect(a.label, 'API Key');
      expect(a.reason, 'needed for the API');
    });

    test('input parses with placeholder', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'input',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.kind, 'input');
      expect(a.label, 'Enter value');
      expect(a.placeholder, 'e.g. my-value');
    });

    test('choose parses options', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'choose',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.kind, 'choose');
      expect(a.question, 'Which deployment target?');
      expect(a.options, ['staging', 'production']);
    });

    test('dropped parses the cap and the count of dropped starts', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'dropped',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.known, isTrue);
      expect(a.cap, 20);
      expect(a.dropped, 3);
    });

    test('sign_in_engine parses engine field', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'sign_in_engine',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.kind, 'sign_in_engine');
      expect(a.engine, 'omp');
    });

    test('refused parses its reasons', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'refused',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.kind, 'refused');
      expect(a.reasons, isNotEmpty);
      expect(a.reasons.every((r) => r.isNotEmpty), isTrue);
    });

    test('uncertain_call parses its reason and the command of each call', () {
      final j = fixture.firstWhere(
        (e) => e['kind'] == 'uncertain_call',
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.known, isTrue);
      expect(a.reason, 'outcome_unknown');
      expect(a.uncertainCalls, [
        'gh api -X POST repos/o/r/issues -f title=Bug',
      ]);
    });

    test('approval, as a client gets it, has the call to read and not the engine session', () {
      final j = jsonDecode(
        File('../../testdata/crew/crew_approval_suspended.json')
            .readAsStringSync(),
      ) as Map<String, dynamic>;
      final a = TaskAction.fromJson(j);
      expect(a.known, isTrue);
      expect(a.kind, 'approval');
      expect(a.approvalTool, 'Bash');
      expect(a.approvalExpiresAt, 1761472201);
      expect(j['action_hash'], isNotEmpty);
      expect(j['tool_input'], {'command': 'echo r15 >> README.md'});
      expect(j.containsKey('session'), isFalse);
      expect(j.containsKey('tree'), isFalse);
    });

    test('CrewmateTask with waiting_action state parses action', () {
      final j = <String, dynamic>{
        'id': 'task-1',
        'ts': 1700000000000,
        'source': 'desktop',
        'prompt': 'test',
        'state': 'waiting_action',
        'action': {'kind': 'connect_github', 'reason': 'to clone x/y'},
      };
      final t = CrewmateTask.fromJson(j);
      expect(t.state, 'waiting_action');
      expect(t.action?.kind, 'connect_github');
      expect(t.action?.reason, 'to clone x/y');
    });
  });
}
