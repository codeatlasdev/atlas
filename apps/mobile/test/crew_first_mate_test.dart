import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/first_mate_sheet.dart';

import 'support/demo_harness.dart';

// The phone's "New task" sheet and the First mate badge (#1259) over the REAL replies of hostd (its serializer writes
// testdata/crew/first_mate.json: `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::first_mate`). Only the transport is a
// fake; it answers from the fixture and records every command, so nothing waits on a timer.

final _fixture = jsonDecode(
  File('../../testdata/crew/first_mate.json').readAsStringSync(),
) as Map<String, dynamic>;

const _server = MacDevice(nodeId: 'srv-1', name: 'north');

class _Server implements Transport {
  _Server({required this.asks});

  /// The server has several crewmates and none is the first mate: `crew_send` is refused with the real `crew.first_mate.ask`.
  final bool asks;
  final calls = <({String cmd, Map<String, dynamic> args})>[];
  final _in = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _in.stream;
  @override
  Future<void> close() => _in.close();
  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    final cmd = m['cmd'] as String;
    final args = (m['args'] as Map?)?.cast<String, dynamic>() ?? const {};
    calls.add((cmd: cmd, args: args));
    final Map<String, dynamic> reply = switch (cmd) {
      'info' => {
        'ok': true,
        'data': {
          'proto': kAppProto,
          'caps': ['first_mate'],
        },
      },
      'crew_send' when asks => {
        'ok': false,
        'error': 'which crewmate takes this?',
        'code': _fixture['crew_send_asks']['code'],
        'args': _fixture['crew_send_asks']['args'],
      },
      'crew_send' => {'ok': true, 'data': _fixture['crew_send']},
      'crewmate_task' => {
        'ok': true,
        'data': {
          'task': {'state': 'queued', 'prompt': args['prompt']},
        },
      },
      'crewmate_set_first_mate' => {
        'ok': true,
        'data': {'first_mate': args['id'], 'group': null},
      },
      _ => {'ok': true, 'data': <String, Object?>{}},
    };
    scheduleMicrotask(() => _in.add(jsonEncode({'id': m['id'], ...reply})));
  }

  List<Map<String, dynamic>> sent(String cmd) => [
    for (final c in calls)
      if (c.cmd == cmd) c.args,
  ];
}

Future<void> _open(WidgetTester t, _Server server) async {
  await t.binding.setSurfaceSize(const Size(393, 1200));
  await t.pumpWidget(
    demoWrap(const Scaffold(body: FirstMateSheet(device: _server)), [
      _server,
    ], transport: () => server),
  );
  await settle(t);
}

Future<void> _type(WidgetTester t, String text) async {
  await t.enterText(find.byType(TextField), text);
  await t.pump();
}

Future<void> _tap(WidgetTester t, String label) async {
  await t.tap(find.text(label));
  await settle(t);
}

void main() {
  group('the replies of hostd', () {
    test('only the first mate carries first_mate; the others omit the key', () {
      final list = [
        for (final j in _fixture['crewmate_list'] as List)
          CrewmateEntry.fromJson({
            'state': 'idle',
            'agent': 'claude',
            'queued': 0,
            ...(j as Map).cast<String, dynamic>(),
          }),
      ];
      expect(
        {for (final c in list) c.name: c.firstMate},
        {'Ana': true, 'Bruno': false, 'Pat': false},
      );
      expect(
        (_fixture['crewmate_list'] as List)
            .skip(1)
            .every((j) => !(j as Map).containsKey('first_mate')),
        isTrue,
        reason: 'the key is omitted when unmarked, as the server writes it',
      );
    });
  });

  group('the New task sheet', () {
    testWidgets('a task goes to the first mate and the sheet says who has it', (
      t,
    ) async {
      final server = _Server(asks: false);
      await _open(t, server);
      await _type(t, 'look');
      await _tap(t, 'Send');
      expect(server.sent('crew_send'), hasLength(1));
      expect(server.sent('crew_send').single['prompt'], 'look');
      expect(server.sent('crew_send').single['source'], 'mobile');
      expect(find.text('Ana has it.'), findsOneWidget);
      // The first mate needs no offer to become one.
      expect(find.textContaining('Make '), findsNothing);
      expect(server.sent('crewmate_task'), isEmpty);
    });

    testWidgets(
      'with none marked it asks, queues nothing, sends on the pick and offers to make the first mate',
      (t) async {
        final server = _Server(asks: true);
        await _open(t, server);
        await _type(t, 'look');
        await _tap(t, 'Send');
        expect(find.text('Send to Ana'), findsOneWidget);
        expect(find.text('Send to Bruno'), findsOneWidget);
        expect(find.text('Send to Pat'), findsOneWidget);
        expect(
          server.sent('crewmate_task'),
          isEmpty,
          reason: 'nothing queued before the pick',
        );

        await _tap(t, 'Send to Bruno');
        expect(server.sent('crewmate_task').single['id'], '<bruno>');
        expect(server.sent('crewmate_task').single['prompt'], 'look');
        expect(find.text('Bruno has it.'), findsOneWidget);

        await _tap(t, 'Make Bruno the first mate');
        expect(server.sent('crewmate_set_first_mate').single, {
          'id': '<bruno>',
        });
        expect(find.text('Bruno is the first mate now.'), findsOneWidget);
        expect(find.textContaining('Make '), findsNothing);
      },
    );
  });
}
