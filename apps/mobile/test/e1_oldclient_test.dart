// E1: alpha.28's own Dart models over the real JSON of a crew server built from main.
import 'dart:convert';
import 'dart:io';
import 'package:flutter_test/flutter_test.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

void main() {
  final dir = Platform.environment['E1_DIR']!;
  test('the previous alpha lists every crewmate and task of the new server', () {
    final list = jsonDecode(File('$dir/crewmate_list.json').readAsStringSync()) as Map<String, dynamic>;
    final crew = parseCrewList(list, 'x').crewmates;
    expect(crew.length, (list['crewmates'] as List).length);
    var n = 0;
    final kinds = <String>{};
    for (final f in Directory(dir).listSync().whereType<File>().where((f) => f.path.split('/').last.startsWith('tasks-'))) {
      final d = jsonDecode(f.readAsStringSync()) as Map<String, dynamic>;
      for (final t in d['tasks'] as List) {
        final task = CrewmateTask.fromJson((t as Map).cast());
        n++;
        if (task.action != null) kinds.add('${(t['action'] as Map)['kind']} -> ${task.action!.kind}');
      }
    }
    // ignore: avoid_print
    print('crewmates: ${crew.length} (${crew.map((c) => '${c.name}:${c.state}').join(', ')})\ntasks: $n | cards: ${kinds.join('; ')}');
    expect(n, greaterThan(0));
  });
}
