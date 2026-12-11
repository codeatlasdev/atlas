// A crew server that can pause a group (`group_status` in `info.caps`) lists `status` on each `group_list` entry and
// answers `group_pause` / `group_resume`; one older sends neither. The Crew tab's group header shows "Paused" and the
// button only then. The reply is the one the Rust serializer wrote (testdata/crew/crew_groups.json, `group_pause`);
// the screen runs against the demo computer with a crew server wrapped around it that keeps the group's status.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/list/crew_screen.dart';

import 'support/demo_harness.dart';

/// The demo computer plus one group, `Alpha`: answers `group_list` with its status, `group_pause` and
/// `group_resume` by changing it, and says in `info.caps` whether it has `group_status`.
class _Groups implements Transport {
  _Groups(this._inner, {required this.withStatusCap}) {
    _inner.incomingLines.listen(_lines.add, onDone: _lines.close);
  }
  final Transport _inner;
  final bool withStatusCap;
  final _lines = StreamController<String>.broadcast();
  final sent = <String>[];
  String status = 'active';

  @override
  Stream<String> get incomingLines => _lines.stream;

  void _reply(Object? id, Object? data) =>
      _lines.add(jsonEncode({'id': id, 'ok': true, 'data': data}));

  Map<String, Object?> get _group => {
    'id': 'alpha',
    'name': 'Alpha',
    'projects': <String>[],
    'created_at': 1,
    'members': <String>[],
    if (withStatusCap) 'status': status,
  };

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    final cmd = req['cmd'] as String? ?? '';
    sent.add(cmd);
    switch (cmd) {
      case 'info':
        _reply(req['id'], {
          'proto': 2,
          'caps': [
            'mobile',
            'crew',
            'crew_groups',
            if (withStatusCap) groupStatusCap,
          ],
          'version': '1.0.0',
          'hostname': 'Demo MacBook',
        });
      case 'group_list':
        _reply(req['id'], {
          'groups': [_group],
        });
      case 'group_pause' || 'group_resume':
        status = cmd == 'group_pause' ? 'paused' : 'active';
        _reply(req['id'], _group);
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

void main() {
  const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

  test(
    'the real group_list says active, the real group_pause reply says paused',
    () {
      final fixture = jsonDecode(
        File('../../testdata/crew/crew_groups.json').readAsStringSync(),
      ) as Map<String, dynamic>;
      final listed = parseCrewGroups(fixture['group_list']);
      expect(listed.map((g) => g.status), ['active', 'active']);
      final paused = CrewGroup.tryParse(fixture['group_pause'])!;
      expect(paused.status, 'paused');
      expect(paused.isPaused, isTrue);
    },
  );

  test('an older server sends no status (active); a status this build does not know holds', () {
    expect(CrewGroup.tryParse({'id': 'g', 'name': 'G'})!.isPaused, isFalse);
    expect(
      CrewGroup.tryParse({'id': 'g', 'name': 'G', 'status': 'quarantined'})!
          .isPaused,
      isTrue,
    );
  });

  Future<_Groups> open(WidgetTester t, {required bool withStatusCap}) async {
    await t.binding.setSurfaceSize(const Size(393, 1400));
    addTearDown(() => t.binding.setSurfaceSize(null));
    late _Groups server;
    await t.pumpWidget(
      demoWrap(
        const CrewScreen(),
        [mac],
        transport: () =>
            server = _Groups(demoTransport(), withStatusCap: withStatusCap),
      ),
    );
    await settle(t);
    return server;
  }

  testWidgets(
    'Pause sends group_pause for that group, then the header says Paused and offers Resume',
    (t) async {
      final server = await open(t, withStatusCap: true);
      expect(find.text('Alpha'), findsOneWidget);
      expect(find.text('Paused'), findsNothing);

      await t.tap(find.byTooltip('Pause group Alpha'));
      await settle(t);
      expect(server.sent.where((c) => c == 'group_pause'), hasLength(1));
      expect(find.text('Paused'), findsOneWidget);
      expect(find.byTooltip('Pause group Alpha'), findsNothing);

      await t.tap(find.byTooltip('Resume group Alpha'));
      await settle(t);
      expect(server.sent.where((c) => c == 'group_resume'), hasLength(1));
      expect(find.text('Paused'), findsNothing);
      expect(find.byTooltip('Pause group Alpha'), findsOneWidget);
    },
  );

  testWidgets(
    'a server without the group_status cap shows the group and no button',
    (t) async {
      await open(t, withStatusCap: false);
      expect(find.text('Alpha'), findsOneWidget);
      expect(find.byTooltip('Pause group Alpha'), findsNothing);
      expect(find.byTooltip('Resume group Alpha'), findsNothing);
    },
  );
}
