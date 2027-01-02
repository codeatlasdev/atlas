import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';

void main() {
  // The phone's crew chat drew another agent's task in the person's bubble.
  test('a task another agent wrote keeps its name, the person\'s has none', () {
    final theirs = CrewmateTask.fromJson({
      'id': 't1',
      'prompt': 'Which branch?',
      'from': {'kind': 'agent', 'name': 'web/codex'},
    });
    final mine = CrewmateTask.fromJson({'id': 't2', 'prompt': 'Go on.'});
    expect([theirs.from, mine.from], ['web/codex', null]);
  });
}
