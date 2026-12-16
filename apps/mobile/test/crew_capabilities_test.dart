// A crewmate's Tools on the phone (#704): the switches write that crewmate's own grants (the same entries the desktop
// writes), what the crew refuses stays off and says whose grants did it, and a server that does not report the
// capability shows nothing. The reply is the one the Rust serializer wrote (testdata/crew/capability_list.json,
// `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::capabilities`).
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_capabilities.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/profile/tools_section.dart';

import 'support/demo_harness.dart';

const _mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

Map<String, dynamic> _fixture() => jsonDecode(
  File('../../testdata/crew/capability_list.json').readAsStringSync(),
) as Map<String, dynamic>;

/// A crew server that answers `capability_list` with the serializer's reply and remembers every write.
class _Server implements Transport {
  _Server(this._inner) {
    _inner.incomingLines.listen(_lines.add, onDone: _lines.close);
  }
  final Transport _inner;
  final _lines = StreamController<String>.broadcast();
  final writes = <Map<String, dynamic>>[];

  @override
  Stream<String> get incomingLines => _lines.stream;

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    switch (req['cmd']) {
      case 'capability_list':
        _lines.add(
          jsonEncode({'id': req['id'], 'ok': true, 'data': _fixture()}),
        );
      case 'crewmate_capability_set':
        writes.add((req['args'] as Map).cast<String, dynamic>());
        _lines.add(
          jsonEncode({
            'id': req['id'],
            'ok': true,
            'data': <String, dynamic>{},
          }),
        );
      default:
        await _inner.sendLine(line);
    }
  }

  @override
  Future<void> close() async {
    await _lines.close();
    await _inner.close();
  }
}

Widget _withConnection(Widget child) => Consumer(
  builder: (context, ref, _) {
    ref.watch(connectionNotifierProvider(_mac));
    return child;
  },
);

Future<_Server> _open(WidgetTester t) async {
  await t.binding.setSurfaceSize(const Size(393, 2400));
  addTearDown(() => t.binding.setSurfaceSize(null));
  late _Server server;
  await t.pumpWidget(
    demoWrap(
      Scaffold(
        body: SingleChildScrollView(
          child: _withConnection(
            const ToolsSection(
              device: _mac,
              crewmateId: 'c1',
              crewmateName: 'Pat',
            ),
          ),
        ),
      ),
      [_mac],
      transport: () => server = _Server(demoTransport()),
    ),
  );
  await settle(t);
  return server;
}

void main() {
  final caps = CrewmateCapabilities.fromList(_fixture())!;
  ToolView tool(String n) => caps.tools.firstWhere((t) => t.name == n);

  test(
    'the real capability_list says what the crewmate lost and who decided',
    () {
      expect(tool('capture').granted, isFalse);
      expect(tool('capture').scope, 'crewmate');
      expect(tool('capture').locked, isFalse);
      // Refused by the crew's own file: a phone cannot switch it back on.
      expect(tool('set_ui').scope, 'crew');
      expect(tool('set_ui').locked, isTrue);
      expect(tool('set_ui').reason, 'no UI work here');
      expect(tool('locate').granted, isTrue);
      for (final core in ['approve', 'ask_user', 'my_capabilities']) {
        expect(tool(core).core, isTrue, reason: core);
        expect(tool(core).locked, isTrue, reason: core);
      }
      final lin = caps.servers.firstWhere((s) => s.name == 'my-lin');
      expect(lin.granted, isTrue);
      expect(lin.rendered, isTrue);
      expect(
        [for (final t in lin.tools) (t.name, t.readOnly)],
        [('create_issue', false), ('get_issue', true)],
      );
    },
  );

  test('a server whose secret the crewmate cannot lease says which', () {
    final linear = caps.servers.firstWhere((s) => s.name == 'linear');
    expect(linear.granted, isTrue);
    expect(linear.rendered, isFalse);
    expect(linear.code, 'secret');
    expect(linear.missingSecrets, ['LINEAR_API_KEY']);
    expect(caps.servers.firstWhere((s) => s.name == 'my-lin').secrets, isEmpty);
  });

  test('a reply with no effective view is no capabilities', () {
    expect(CrewmateCapabilities.fromList({'servers': []}), isNull);
  });

  test('a switch writes the entries the desktop writes', () {
    expect(toolEdit('c1', 'locate', on: false), {
      'id': 'c1',
      'set': [
        {
          'id': 'tool:locate',
          'effect': 'deny',
          'tools': ['locate'],
        },
      ],
    });
    expect(toolEdit('c1', 'locate', on: true), {
      'id': 'c1',
      'remove': ['tool:locate'],
    });
    expect(serverEdit('c1', 'docs', on: true), {
      'id': 'c1',
      'set': [
        {'id': 'allow:docs', 'effect': 'allow', 'server': 'docs'},
      ],
      'remove': ['deny:docs'],
    });
    expect(serverEdit('c1', 'docs', on: false)['remove'], ['allow:docs']);
  });

  testWidgets('switching a tool off sends one deny entry for that tool', (
    t,
  ) async {
    final server = await _open(t);
    await t.tap(find.byKey(const Key('tools-switch-locate')));
    await settle(t);
    expect(server.writes, [toolEdit('c1', 'locate', on: false)]);
  });

  testWidgets('a revoked tool turns back on by removing its entry', (t) async {
    final server = await _open(t);
    await t.tap(find.byKey(const Key('tools-switch-capture')));
    await settle(t);
    expect(server.writes, [toolEdit('c1', 'capture', on: true)]);
  });

  testWidgets('what the crew refuses stays off, says so, and sends nothing', (
    t,
  ) async {
    final server = await _open(t);
    final sw = t.widget<Switch>(find.byKey(const Key('tools-switch-set_ui')));
    expect(sw.value, isFalse);
    expect(sw.onChanged, isNull);
    expect(find.byKey(const Key('tools-hint-set_ui')), findsOneWidget);
    expect(find.textContaining('no UI work here'), findsOneWidget);
    await t.tap(
      find.byKey(const Key('tools-switch-set_ui')),
      warnIfMissed: false,
    );
    expect(server.writes, isEmpty);
  });

  testWidgets('the core tools are on and cannot be switched', (t) async {
    await _open(t);
    for (final core in ['approve', 'ask_user', 'my_capabilities']) {
      final sw = t.widget<Switch>(find.byKey(Key('tools-switch-$core')));
      expect(sw.value, isTrue, reason: core);
      expect(sw.onChanged, isNull, reason: core);
    }
  });

  testWidgets(
    'a server that needs a secret the crewmate cannot lease says which',
    (t) async {
      await _open(t);
      expect(find.byKey(const Key('tools-hint-linear')), findsOneWidget);
      expect(find.textContaining('LINEAR_API_KEY'), findsOneWidget);
    },
  );

  testWidgets('a server is a switch too, with what each of its tools does', (
    t,
  ) async {
    final server = await _open(t);
    expect(find.textContaining('get_issue (reads)'), findsOneWidget);
    expect(find.textContaining('create_issue (acts outside)'), findsOneWidget);
    await t.tap(find.byKey(const Key('tools-switch-my-lin')));
    await settle(t);
    expect(server.writes, [serverEdit('c1', 'my-lin', on: false)]);
  });
}
