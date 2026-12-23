import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/crew_updating.dart';

import 'support/demo_harness.dart';

// #1245: a crew server that announces an update is "Updating" for its window only, and what waits for it
// goes on when it is back or the window is over. A server that says nothing is never "Updating".

const _device = MacDevice(nodeId: 'mac-1', name: 'box');

class _Host implements Transport {
  _Host({this.upgrading = false});
  final _in = StreamController<String>.broadcast();
  bool upgrading;
  @override
  Stream<String> get incomingLines => _in.stream;
  @override
  Future<void> close() => _in.close();
  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    final data = m['cmd'] == 'info'
        ? {
            'proto': 2,
            if (upgrading) 'upgrading': {'wait_s': 1},
          }
        : <String, Object?>{};
    scheduleMicrotask(
      () => _in.add(jsonEncode({'id': m['id'], 'ok': true, 'data': data})),
    );
  }

  void push(Map<String, Object?> e) => _in.add(jsonEncode(e));
}

Future<(ProviderContainer, _Host)> _connected() async {
  final host = _Host();
  final c = ProviderContainer(
    overrides: [
      macStorageProvider.overrideWithValue(DemoStorage([_device])),
      transportFactoryProvider.overrideWithValue((_, _) async => host),
    ],
  );
  addTearDown(c.dispose);
  c.listen(connectionNotifierProvider(_device), (_, _) {});
  c.listen(crewUpdatingProvider(_device), (_, _) {});
  await c.read(connectionNotifierProvider(_device).future);
  await pumpEventQueue();
  return (c, host);
}

void main() {
  test('an announced update is over after its window, and only then', () async {
    final (c, host) = await _connected();
    expect(c.read(crewUpdatingProvider(_device)), isFalse);
    host.push({'ev': 'hostd_upgrading', 'wait_s': 1});
    await pumpEventQueue();
    expect(c.read(crewUpdatingProvider(_device)), isTrue);
    var sent = false;
    final waiting = c
        .read(crewUpdatingProvider(_device).notifier)
        .whenBack()
        .then((_) => sent = true);
    await pumpEventQueue();
    expect(sent, isFalse);
    await waiting;
    expect(c.read(crewUpdatingProvider(_device)), isFalse);
  });

  test(
    'a phone that connects, and opens the screen, mid-update is told',
    () async {
      final host = _Host(upgrading: true);
      final c = ProviderContainer(
        overrides: [
          macStorageProvider.overrideWithValue(DemoStorage([_device])),
          transportFactoryProvider.overrideWithValue((_, _) async => host),
        ],
      );
      addTearDown(c.dispose);
      c.listen(connectionNotifierProvider(_device), (_, _) {});
      await c.read(connectionNotifierProvider(_device).future);
      await pumpEventQueue();
      // No push at all: `info` on connect said it, before anything watched.
      c.listen(crewUpdatingProvider(_device), (_, _) {});
      await pumpEventQueue();
      expect(c.read(crewUpdatingProvider(_device)), isTrue);
    },
  );

  test('a server that no longer says it is upgrading is back', () async {
    final (c, host) = await _connected();
    host.push({'ev': 'hostd_upgrading', 'wait_s': 120});
    await pumpEventQueue();
    host.upgrading = true;
    await pumpEventQueue();
    host.upgrading = false;
    await c.read(crewUpdatingProvider(_device).notifier).whenBack();
    expect(c.read(crewUpdatingProvider(_device)), isFalse);
  });
}
