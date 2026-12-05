// #806: the owner edits a group's repositories from the Crew tab's group header: the dialog starts with the group's
// current ones, what is typed goes to `group_update` as a list for that group, and a refusal of the server (a bad URL)
// is said instead of thrown. The screen runs against the demo computer with a crew server wrapped around it that
// keeps one group and normalizes like hostd does not: it only records what it was sent.
import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/list/crew_screen.dart';

import 'support/demo_harness.dart';

class _Groups implements Transport {
  _Groups(this._inner) {
    _inner.incomingLines.listen(_lines.add, onDone: _lines.close);
  }
  final Transport _inner;
  final _lines = StreamController<String>.broadcast();
  final updates = <Map<String, dynamic>>[];
  List<String> projects = ['https://github.com/acme/alpha'];
  bool refuse = false;

  @override
  Stream<String> get incomingLines => _lines.stream;

  void _reply(Object? id, Map<String, Object?> body) =>
      _lines.add(jsonEncode({'id': id, ...body}));

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    final cmd = req['cmd'] as String? ?? '';
    switch (cmd) {
      case 'info':
        _reply(req['id'], {
          'ok': true,
          'data': {
            'proto': 2,
            'caps': ['mobile', 'crew', 'crew_groups'],
            'version': '1.0.0',
            'hostname': 'Demo MacBook',
          },
        });
      case 'group_list':
        _reply(req['id'], {
          'ok': true,
          'data': {
            'groups': [
              {
                'id': 'alpha',
                'name': 'Alpha',
                'projects': projects,
                'created_at': 1,
                'members': <String>[],
              },
            ],
          },
        });
      case 'group_update':
        updates.add(req['args'] as Map<String, dynamic>? ?? req);
        if (refuse) {
          _reply(req['id'], {
            'ok': false,
            'error': 'projects: not a repository URL',
          });
        } else {
          projects = List<String>.from(
            ((req['args'] as Map?) ?? req)['projects'] as List,
          );
          _reply(req['id'], {'ok': true, 'data': <String, Object?>{}});
        }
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

  test('what is typed is a list: spaces or commas separate it, a lone dash is empty', () {
    expect(
      parseGroupProjects(
        'https://github.com/a/b  git@github.com:a/c.git,https://github.com/a/d\n',
      ),
      [
        'https://github.com/a/b',
        'git@github.com:a/c.git',
        'https://github.com/a/d',
      ],
    );
    expect(parseGroupProjects('-'), isEmpty);
    expect(parseGroupProjects('  '), isEmpty);
    expect(parseGroupProjects('https://github.com/a/-'), [
      'https://github.com/a/-',
    ]);
  });

  Future<_Groups> open(WidgetTester t) async {
    await t.binding.setSurfaceSize(const Size(393, 1400));
    addTearDown(() => t.binding.setSurfaceSize(null));
    late _Groups server;
    await t.pumpWidget(
      demoWrap(const CrewScreen(), [
        mac,
      ], transport: () => server = _Groups(demoTransport())),
    );
    await settle(t);
    return server;
  }

  testWidgets(
    'the pencil asks with the current repositories and sends the typed ones for that group',
    (t) async {
      final server = await open(t);
      await t.tap(find.byTooltip('Edit repositories of group Alpha'));
      await settle(t);
      expect(
        t.widget<TextField>(find.byType(TextField)).controller!.text,
        'https://github.com/acme/alpha',
        reason: 'the dialog starts with what the group has',
      );

      await t.enterText(
        find.byType(TextField),
        'https://github.com/acme/alpha git@github.com:acme/beta.git',
      );
      await t.tap(find.text('Save'));
      await settle(t);
      expect(server.updates, hasLength(1));
      expect(server.updates.single['id'], 'alpha');
      expect(server.updates.single['projects'], [
        'https://github.com/acme/alpha',
        'git@github.com:acme/beta.git',
      ]);

      // Cancel sends nothing.
      await t.tap(find.byTooltip('Edit repositories of group Alpha'));
      await settle(t);
      await t.tap(find.text('Cancel'));
      await settle(t);
      expect(server.updates, hasLength(1));
    },
  );

  testWidgets('a refusal of the server is said in a snackbar', (t) async {
    final server = await open(t);
    server.refuse = true;
    await t.tap(find.byTooltip('Edit repositories of group Alpha'));
    await settle(t);
    await t.enterText(find.byType(TextField), 'nonsense');
    await t.tap(find.text('Save'));
    await settle(t);
    expect(find.textContaining('not a repository URL'), findsOneWidget);
  });
}
