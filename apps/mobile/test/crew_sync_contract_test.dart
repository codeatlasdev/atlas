import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_sync.dart';

// `crew_sync` (R12 #709) as hostd's own serializer writes it: the fixtures are produced by Rust (UPDATE_FIXTURES=1 cargo
// test -p atlas-host crew::tests::stream_sync), never by hand; the desktop reads the same files.
Map<String, dynamic> obj(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

void main() {
  test('the capability is the name a client asks for', () {
    expect(syncCap, 'crew_sync');
  });

  test('a snapshot hands out a cursor and says why', () {
    final r = SyncReply.tryParse(obj('crew_sync_snapshot.json'));
    expect(r, isA<SyncSnapshot>());
    expect((r as SyncSnapshot).reason, 'first');
    expect(r.cursor, matches(RegExp(r'^e1\.\d+$')));
  });

  test('unchanged is the cursor and nothing else', () {
    final j = obj('crew_sync_unchanged.json');
    final r = SyncReply.tryParse(j);
    expect(r, isA<SyncUnchanged>());
    expect(r!.cursor, j['cursor']);
  });

  test('a delta names the changed rows, the whole tasks and the crewmates whose tasks changed', () {
    final r = SyncReply.tryParse(obj('crew_sync_delta.json')) as SyncDelta;
    expect(r.crewmates.map((c) => c['id']), ['crewmate-1']);
    expect((r.crewmates.single['last'] as Map)['state'], 'done');
    expect(
      r.tasks.map(
        (t) => ((t['task'] as Map)['id'], (t['task'] as Map)['state']),
      ),
      [('task-1', 'done')],
    );
    expect(r.tasksChanged, isEmpty);
    expect(r.removed, isEmpty);
    expect(r.more, isFalse);
  });

  test('a state this build does not know, or no cursor, is not an answer', () {
    expect(SyncReply.tryParse({'state': 'rebased', 'cursor': 'e.1'}), isNull);
    expect(SyncReply.tryParse({'state': 'unchanged'}), isNull);
    expect(SyncReply.tryParse(null), isNull);
  });

  test('rows replace by id, new ones are added and removed ones go', () {
    final merged = mergeById<Map<String, String>>(
      [
        {'id': 'a', 'n': 'old'},
        {'id': 'b', 'n': 'other'},
      ],
      [
        {'id': 'a', 'n': 'new'},
        {'id': 'c', 'n': 'added'},
      ],
      (r) => r['id']!,
      ['b'],
    );
    expect(merged.map((r) => '${r['id']}:${r['n']}'), ['a:new', 'c:added']);
  });

  test('a changed task replaces its own and a new one lands where its creation puts it', () {
    final held = [
      (id: 'c', ts: 300, s: ''),
      (id: 'b', ts: 200, s: 'running'),
      (id: 'a', ts: 100, s: ''),
    ];
    final merged = mergeTasks(
      held,
      [
        (id: 'b', ts: 200, s: 'done'),
        (id: 'd', ts: 250, s: ''),
        (id: 'e', ts: 50, s: ''),
        (id: 'f', ts: 400, s: ''),
      ],
      (t) => t.id,
      (t) => t.ts,
    );
    expect(merged.map((t) => t.id), ['f', 'c', 'd', 'b', 'a', 'e']);
    expect(merged.firstWhere((t) => t.id == 'b').s, 'done');
  });

  test('the same page twice changes nothing the second time', () {
    final d = SyncReply.tryParse(obj('crew_sync_delta.json')) as SyncDelta;
    final once = mergeById<Map<String, dynamic>>(
      const [],
      d.crewmates,
      (r) => r['id'] as String,
    );
    final twice = mergeById<Map<String, dynamic>>(
      once,
      d.crewmates,
      (r) => r['id'] as String,
    );
    expect(twice, once);
  });
}
