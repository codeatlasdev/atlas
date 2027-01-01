// The list is on screen from what the phone kept, before the computer answers, and never goes blank while it
// is being read.

import 'dart:async';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/roster/roster_cache.dart';

import 'support/demo_harness.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

ScriptedComputer _computer({Completer<Answer>? overview}) => ScriptedComputer({
  'info': (_) => const Answer({
    'proto': kAppProto,
    'caps': ['one_agent'],
    'scopes': ['read'],
  }),
  'project_list': (_) => const Answer({'projects': <Object>[]}),
  'agent_status_all': (_) => const Answer({'panes': <String, Object?>{}}),
  'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
  'agents_overview': (_) =>
      overview?.future ??
      const Answer({
        'rev': '1',
        'agents': [
          {
            'id': 'chat:a',
            'conversation': 'a',
            'kind': 'chat',
            'agent': 'claude',
            'title': 'Payments',
            'state': 'working',
            'last': 'The webhook is fixed.',
          },
        ],
      }),
});

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late Directory dir;
  setUp(() => dir = Directory.systemTemp.createTempSync('roster'));
  tearDown(() => dir.deleteSync(recursive: true));

  ProviderContainer phone(Future<Transport> Function() dial) {
    final c = ProviderContainer(
      retry: (_, _) => null,
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage(const [_mac])),
        transportFactoryProvider.overrideWithValue((_, _) => dial()),
        rosterDirProvider.overrideWith((_) async => dir),
      ],
    );
    return c;
  }

  Future<void> wait([int ms = 300]) =>
      Future<void>.delayed(Duration(milliseconds: ms));

  Future<void> readOnce() async {
    final first = phone(() async => _computer());
    first.listen(computerAgentsProvider(_mac), (_, _) {});
    await wait();
    first.dispose();
    await wait(100);
  }

  test('after a restart the list is there with no computer in reach', () async {
    await readOnce();
    final c = phone(() => Completer<Transport>().future);
    addTearDown(c.dispose);
    c.listen(computerAgentsProvider(_mac), (_, _) {});
    await wait();
    final row = c.read(computerAgentsProvider(_mac)).rows.single;
    expect(
      (row.pane, row.title, row.said),
      ('chat:a', 'Payments', 'The webhook is fixed.'),
    );
    expect(row.group, AgentGroup.working);
  });

  test('while the chats are being read the kept rows stay', () async {
    await readOnce();
    final answer = Completer<Answer>();
    final c = phone(() async => _computer(overview: answer));
    addTearDown(c.dispose);
    final seen = <int>[];
    c.listen(computerAgentsProvider(_mac), (_, next) {
      if (next.rows.isEmpty && !next.loading) seen.add(0);
      seen.add(next.rows.length);
    }, fireImmediately: true);
    await wait(600);
    expect(c.read(computerAgentsProvider(_mac)).rows, hasLength(1));
    answer.complete(const Answer({'rev': '2', 'agents': <Object>[]}));
    await wait(600);
    // Gone only once the computer said so.
    expect(c.read(computerAgentsProvider(_mac)).rows, isEmpty);
    expect(seen.skipWhile((n) => n == 0).takeWhile((n) => n == 1), isNotEmpty);
  });

  test('an unpaired computer leaves nothing kept', () async {
    await readOnce();
    expect(dir.listSync(), isNotEmpty);
    final c = phone(() => Completer<Transport>().future);
    addTearDown(c.dispose);
    await c.read(rosterCacheProvider).forget(_mac.nodeId);
    expect(dir.listSync(), isEmpty);
  });
}
