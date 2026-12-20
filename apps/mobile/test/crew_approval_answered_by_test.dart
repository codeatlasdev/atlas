// #1315: a call another person answered first stays in the thread as "Answered by Ana · 14:02 · Allowed" instead of
// vanishing. The event is the one hostd really sends (`testdata/crew/approval_done_answered_by.json`, written by its own
// test); the crewmate list is the real `crewmate_list.json` with that call pending, then not.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart' show Space;
import 'package:atlas_mobile/core/ui/attention_card.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_button.dart';
import 'package:atlas_mobile/features/crew/chat/composer.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_chat_screen.dart';
import 'package:atlas_mobile/features/crew/chat/working_row.dart';

import 'support/demo_harness.dart';
import 'support/not_clipped.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

Map<String, dynamic> _json(String name) =>
    (jsonDecode(File('../../testdata/crew/$name').readAsStringSync()) as Map)
        .cast<String, dynamic>();

/// The event as hostd sent it, with what the test changes.
Map<String, dynamic> _done([Map<String, dynamic> change = const {}]) => {
  ..._json('approval_done_answered_by.json'),
  ...change,
};

/// A crew server with one crewmate whose task `task-1` holds a call (`req-1`, the fixture's) until it is answered.
class _Server implements Transport {
  final _in = StreamController<String>.broadcast();
  bool pending = true;
  final approvals = <Map<String, dynamic>>[];

  @override
  Stream<String> get incomingLines => _in.stream;

  @override
  Future<void> close() async {
    if (!_in.isClosed) await _in.close();
  }

  void emit(Map<String, dynamic> event) => _in.add(jsonEncode(event));

  Map<String, dynamic> _list() {
    final real = _json('crewmate_list.json');
    final first = Map<String, dynamic>.of(
      (real['crewmates'] as List).first as Map<String, dynamic>,
    );
    first['id'] = 'crewmate-1';
    first['state'] = pending ? 'needs_you' : 'idle';
    first['running_task'] = {'id': 'task-1', 'pane': 'crew:crewmate-1:task-1'};
    if (pending) {
      first['pending_approval'] = {
        'req': 'req-1',
        'tool_name': 'Bash',
        'tool_input': {'command': 'ls'},
        'pane_key': 'crew:crewmate-1:task-1',
      };
    } else {
      first.remove('pending_approval');
    }
    return {
      ...real,
      'crewmates': [first],
    };
  }

  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    final Object data = switch (m['cmd']) {
      'info' => {'proto': kAppProto},
      'crew_servers' => {'servers': []},
      'crewmate_list' => _list(),
      'crewmate_tasks' => {
        'tasks': [
          {
            'id': 'task-1',
            'ts': _now(),
            'source': 'mobile',
            'prompt': 'list the files',
            'state': 'running',
            'started_at': _now(),
          },
        ],
      },
      'agent_approve' => () {
        approvals.add((m['args'] as Map).cast<String, dynamic>());
        pending = false;
        return <String, dynamic>{};
      }(),
      _ => <String, dynamic>{},
    };
    scheduleMicrotask(
      () => _in.add(jsonEncode({'id': m['id'], 'ok': true, 'data': data})),
    );
  }
}

int _now() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

String _clock(int unixSeconds) {
  final t = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  String two(int n) => n.toString().padLeft(2, '0');
  return '${two(t.hour)}:${two(t.minute)}';
}

Future<_Server> _open(WidgetTester t, {double scale = 1}) async {
  await t.binding.setSurfaceSize(const Size(393, 852));
  addTearDown(() => t.binding.setSurfaceSize(null));
  t.platformDispatcher.textScaleFactorTestValue = scale;
  addTearDown(t.platformDispatcher.clearAllTestValues);
  final server = _Server();
  await t.pumpWidget(
    demoWrap(const CrewmateChatScreen(device: _mac, crewmateId: 'crewmate-1'), [
      _mac,
    ], transport: () => server),
  );
  await settle(t);
  expect(find.text('Allow once'), findsOneWidget);
  return server;
}

void main() {
  final at =
      _json('approval_done_answered_by.json')['answered_by']['at'] as int;

  testWidgets('the call Ana answered stays in the thread, resolved', (t) async {
    final server = await _open(t);
    server.pending = false;
    server.emit(_done());
    await settle(t);
    expect(
      find.text('Answered by Ana · ${_clock(at)} · Telegram · Allowed'),
      findsOneWidget,
    );
    // Resolved: nothing left to press, and the call itself is still on the card.
    expect(find.text('Allow once'), findsNothing);
    expect(find.text('Deny'), findsNothing);
    expect(find.text('ls'), findsOneWidget);
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  testWidgets('a denial reads Denied', (t) async {
    final server = await _open(t);
    server.pending = false;
    server.emit(_done({'decision': 'deny'}));
    await settle(t);
    expect(
      find.text('Answered by Ana · ${_clock(at)} · Telegram · Denied'),
      findsOneWidget,
    );
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  testWidgets('a hostd from before the device says who and when only', (
    t,
  ) async {
    final server = await _open(t);
    server.pending = false;
    final by = {...(_done()['answered_by'] as Map)}..remove('device');
    server.emit(_done({'answered_by': by}));
    await settle(t);
    expect(
      find.text('Answered by Ana · ${_clock(at)} · Allowed'),
      findsOneWidget,
    );
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  testWidgets('a call nobody answered (a timeout) leaves no card', (t) async {
    final server = await _open(t);
    server.pending = false;
    server.emit(
      _done({'decision': 'timeout', 'source': 'timeout', 'answered_by': null}),
    );
    await settle(t);
    expect(find.textContaining('Answered by'), findsNothing);
    expect(find.text('Allow once'), findsNothing);
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  testWidgets('my own answer is not shown back to me as "Answered by"', (
    t,
  ) async {
    final server = await _open(t);
    await t.tap(find.text('Allow once'));
    // hostd's event for my own answer names me too.
    server.emit(_done());
    await settle(t);
    expect(server.approvals.single['allow'], true);
    expect(find.textContaining('Answered by'), findsNothing);
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  group('at the largest text size', () {
    testWidgets('the header pill and the mode pill hold their text', (t) async {
      await _open(t, scale: 3);
      final name = find.text(
        ((_json('crewmate_list.json')['crewmates'] as List).first
                as Map)['name']
            as String,
      );
      expectNotClipped(t, name, reason: 'the crewmate name is cut off');
      expectNotClipped(
        t,
        find.descendant(
          of: find.byType(ModeButton),
          matching: find.byType(Text),
        ),
        reason: 'the permission mode is cut off',
      );
      await t.pumpWidget(const SizedBox());
      await settle(t);
    });

    testWidgets('the answered card is as wide as the thread, its face above', (
      t,
    ) async {
      final server = await _open(t, scale: 3);
      server.pending = false;
      server.emit(_done());
      await settle(t);
      final card = find.byType(AttentionCard);
      expect(card, findsOneWidget);
      // Beside the face the card gives up its width to it: at this size its words wrap one or two a line.
      expect(
        t.getSize(card).width,
        greaterThanOrEqualTo(393 - 2 * Space.lg - 1),
        reason: 'the card is squeezed beside the crewmate face',
      );
      await t.pumpWidget(const SizedBox());
      await settle(t);
    });

    // The thread reserves room under its last card for the working row and the composer floating over it: reserved as
    // dp, not as text, so the pending call ran under both once the text grew.
    for (final scale in [1.0, 1.7, 3.0]) {
      testWidgets(
        'the pending call ends above the working row and the composer at text scale $scale',
        (t) async {
          await _open(t, scale: scale);
          final card = t.getRect(find.text('Comment or more options')).bottom;
          final working = find.byType(CrewmateWorkingRow);
          expect(working, findsOneWidget);
          expect(
            card,
            lessThanOrEqualTo(t.getRect(working).top),
            reason: 'the call runs under "is working"',
          );
          expect(
            t.getRect(working).bottom,
            lessThanOrEqualTo(t.getRect(find.byType(ChatComposer)).top + 0.5),
            reason: 'the working row runs under the composer',
          );
          await t.pumpWidget(const SizedBox());
          await settle(t);
        },
      );
    }
  });
}
