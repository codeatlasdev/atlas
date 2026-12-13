import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/crew_sync_provider.dart';
import 'package:atlas_mobile/features/crew/run/crew_text_provider.dart';

import 'support/demo_harness.dart';

// The phone against a crew server that keeps a cursor (`crew_sync`, R12 #709): the first cursor is taken before the list
// is read, a push of a task asks what changed after the cursor instead of reading every crewmate and every task
// again, a snapshot reads everything as before, a server without the command is left alone, and the reply as it is
// written grows from `crew_text` pushes. The scripted server answers with the fixtures hostd's own serializer wrote.

const _device = MacDevice(nodeId: 'mac-1', name: 'Studio');

Map<String, dynamic> fixture(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;
List<dynamic> fixtureList(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as List<dynamic>;

/// A crew server that records what it was asked and answers from [answer] (null: the command is unknown to it).
class _Host implements Transport {
  _Host(this.answer);
  final Object? Function(String cmd, Map<String, dynamic> args) answer;
  final asked = <(String, Map<String, dynamic>)>[];
  final _in = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _in.stream;
  @override
  Future<void> close() => _in.close();

  /// A push, as the server sends one.
  void push(Map<String, dynamic> ev) => _in.add(jsonEncode(ev));

  List<String> cmds() => [for (final a in asked) a.$1];

  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    final cmd = m['cmd'] as String;
    final args = (m['args'] as Map?)?.cast<String, dynamic>() ?? const {};
    asked.add((cmd, args));
    final data = cmd == 'info' ? {'proto': 2} : answer(cmd, args);
    scheduleMicrotask(() {
      if (_in.isClosed) return;
      _in.add(
        jsonEncode(
          data == null
              ? {
                  'id': m['id'],
                  'ok': false,
                  'error':
                      'bad request: unknown variant `$cmd`, expected one of …',
                }
              : {'id': m['id'], 'ok': true, 'data': data},
        ),
      );
    });
  }
}

Map<String, dynamic> _row(String state) => {
  'id': 'crewmate-1',
  'name': 'Pat',
  'role': 'r',
  'agent': 'claude',
  'approval': 'ask',
  'mode': 'ask',
  'state': 'idle',
  'queued': 0,
  'last': {'text': 'old', 'state': state, 'ts': 1},
};

Map<String, dynamic> _task(String state) => {
  'id': 'task-1',
  'ts': 1700000000,
  'source': 'desktop',
  'prompt': 'go',
  'state': state,
};

/// The numbered, slim `crewmate_task` push as hostd's serializer writes it, with the task in [state].
Map<String, dynamic> _slim(String state) {
  final e = fixture('crewmate_task_slim_event.json');
  return {
    ...e,
    'task': {...(e['task'] as Map<String, dynamic>), 'state': state},
  };
}

ProviderContainer _container(_Host host) {
  final c = ProviderContainer(
    overrides: [
      macStorageProvider.overrideWithValue(DemoStorage([_device])),
      transportFactoryProvider.overrideWithValue((_, _) async => host),
    ],
  );
  addTearDown(c.dispose);
  c.listen(connectionNotifierProvider(_device), (_, _) {});
  return c;
}

Future<void> _settle() async {
  for (var i = 0; i < 10; i++) {
    await pumpEventQueue();
  }
}

void main() {
  late Map<String, dynamic> Function() syncAnswer;
  late _Host host;
  late ProviderContainer c;

  Object? server(String cmd, Map<String, dynamic> args) => switch (cmd) {
    'push_wants' => {
      'caps': ['crew_run_events', 'crew_stream', 'crew_sync'],
    },
    'crew_sync' =>
      args['since'] == null ? fixture('crew_sync_snapshot.json') : syncAnswer(),
    'crewmate_list' => {
      'crewmates': [_row('running')],
      'paused': false,
    },
    'crewmate_tasks' => {
      'tasks': [_task('running')],
    },
    'crew_text_since' => fixture('crew_text_since.json'),
    _ => <String, Object?>{},
  };

  setUp(() async {
    syncAnswer = () => fixture('crew_sync_delta.json');
    host = _Host(server);
    c = _container(host);
    // Both lists are open, as on the Crew tab with a thread on screen.
    c.listen(crewProvider(_device), (_, _) {});
    c.listen(crewmateTasksProvider((_device, 'crewmate-1')), (_, _) {});
    await c.read(crewProvider(_device).future);
    await c.read(crewmateTasksProvider((_device, 'crewmate-1')).future);
  });

  test('the cursor is taken before the list is read', () {
    final cmds = host.cmds();
    expect(
      c.read(crewSyncProvider(_device)),
      fixture('crew_sync_snapshot.json')['cursor'],
    );
    expect(cmds.indexOf('crew_sync'), lessThan(cmds.indexOf('crewmate_list')));
  });

  test(
    'a task push asks what changed and does not read the lists again',
    () async {
      host.asked.clear();
      host.push(_slim('done'));
      await _settle();
      expect(host.cmds(), ['crew_sync']);
      final ask = host.asked.single.$2;
      expect(ask['since'], fixture('crew_sync_snapshot.json')['cursor']);
      expect(ask['watch'], ['crewmate-1']);
      // The changed row replaced the held one, and the changed task the held task.
      final list = c.read(crewProvider(_device)).requireValue;
      expect(list.crewmates.single.id, 'crewmate-1');
      final tasks = c
          .read(crewmateTasksProvider((_device, 'crewmate-1')))
          .requireValue;
      expect(tasks, hasLength(1));
      expect(tasks.single.state, 'done');
      expect(
        c.read(crewSyncProvider(_device)),
        fixture('crew_sync_delta.json')['cursor'],
      );
    },
  );

  test('a snapshot (hostd restarted) reads everything as before, from the new cursor', () async {
    syncAnswer = () => {
      'state': 'snapshot',
      'reason': 'epoch',
      'cursor': 'e2.0',
    };
    host.asked.clear();
    host.push(_slim('running'));
    await _settle();
    expect(
      host.cmds(),
      containsAll(['crew_sync', 'crewmate_list', 'crewmate_tasks']),
    );
    expect(c.read(crewSyncProvider(_device)), 'e2.0');
  });

  test(
    'nothing changed leaves what is held and only moves the cursor',
    () async {
      syncAnswer = () => fixture('crew_sync_unchanged.json');
      final before = c.read(crewProvider(_device)).requireValue;
      host.asked.clear();
      host.push(_slim('running'));
      await _settle();
      expect(host.cmds(), ['crew_sync']);
      expect(
        identical(c.read(crewProvider(_device)).requireValue, before),
        isTrue,
      );
    },
  );

  test('a crew_resync (the phone was cut off) asks what changed', () async {
    host.asked.clear();
    host.push({'ev': 'crew_resync', 'reason': 'slow_client'});
    await _settle();
    expect(host.cmds(), ['crew_sync']);
  });

  test(
    'the reply grows from crew_text pushes and goes when the task settles',
    () async {
      final chunks = fixtureList('crew_text_chunks.json');
      c.listen(crewTextProvider(_device), (_, _) {});
      for (final raw in chunks.take(2)) {
        host.push((raw as Map).cast<String, dynamic>());
      }
      await _settle();
      expect(
        c.read(crewTextProvider(_device))['task-1']?.live,
        'Looking at the failing tests, ',
      );
      host.push(_slim('done'));
      await _settle();
      expect(c.read(crewTextProvider(_device)).containsKey('task-1'), isFalse);
    },
  );

  test(
    'a chunk that skips reads what the server holds from where the phone is',
    () async {
      c.listen(crewTextProvider(_device), (_, _) {});
      final chunks = fixtureList('crew_text_chunks.json');
      host.asked.clear();
      host.push((chunks[0] as Map).cast<String, dynamic>());
      host.push((chunks[2] as Map).cast<String, dynamic>());
      await _settle();
      final since = host.asked.firstWhere((a) => a.$1 == 'crew_text_since').$2;
      expect(since['message'], 'message-1');
      expect(since['offset'], 14);
      expect(
        c.read(crewTextProvider(_device))['task-1']?.messages.first.id,
        'message-1',
      );
    },
  );

  test('a server that does not know crew_sync is left alone: its lists are read as they always were', () async {
    final old = _Host(
      (cmd, args) => cmd == 'crew_sync' ? null : server(cmd, args),
    );
    final c2 = _container(old);
    c2.listen(crewProvider(_device), (_, _) {});
    await c2.read(crewProvider(_device).future);
    expect(c2.read(crewSyncProvider(_device)), isNull);
    old.asked.clear();
    old.push(_slim('done'));
    await _settle();
    // The old way: a task push reads the list again, and nothing asks for a cursor.
    expect(old.cmds(), contains('crewmate_list'));
    expect(old.cmds(), isNot(contains('crew_sync')));
  });
}
