// What a crew group carries for its members (#805) on the phone: its instructions and secrets and the defaults
// for new crewmates, edited from the group's header. A secret goes out only after Face ID, and its value is in no
// reply the phone reads (hostd lists names). The replies are the ones the Rust serializer wrote
// (testdata/crew/crew_groups.json, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::groups`).
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/auth/device_auth.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/list/crew_group_config_sheet.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';

const _mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

Map<String, dynamic> _fixture() =>
    jsonDecode(File('../../testdata/crew/crew_groups.json').readAsStringSync())
        as Map<String, dynamic>;

/// A crew server that keeps one group's instructions and secret names, and remembers every group command sent.
class _Server implements Transport {
  _Server(this._inner) {
    _inner.incomingLines.listen(_lines.add, onDone: _lines.close);
  }
  final Transport _inner;
  final _lines = StreamController<String>.broadcast();
  final sent = <Map<String, dynamic>>[];
  String instructions = 'Reports are in Portuguese.';
  final names = <String>['GITHUB_TOKEN'];

  @override
  Stream<String> get incomingLines => _lines.stream;

  void _reply(Object? id, Object? data) =>
      _lines.add(jsonEncode({'id': id, 'ok': true, 'data': data}));

  List<Map<String, dynamic>> of(String cmd) => [
    for (final m in sent)
      if (m['cmd'] == cmd) m,
  ];

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    final cmd = req['cmd'] as String? ?? '';
    final args = (req['args'] as Map?)?.cast<String, dynamic>() ?? {};
    if (cmd.startsWith('group_')) sent.add(req);
    switch (cmd) {
      case 'group_instructions':
        _reply(req['id'], {'id': args['id'], 'text': instructions});
      case 'group_instructions_set':
        instructions = args['text'] as String;
        _reply(req['id'], {'id': args['id']});
      case 'group_secrets':
        _reply(req['id'], {'names': names});
      case 'group_secret_set':
        names.add(args['key'] as String);
        _reply(req['id'], <String, dynamic>{});
      case 'group_secret_delete':
        names.remove(args['key']);
        _reply(req['id'], <String, dynamic>{});
      case 'group_defaults_set':
        _reply(req['id'], {'id': args['id']});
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

Future<_Server> _open(WidgetTester t, DeviceAuth auth, CrewGroup group) async {
  await t.binding.setSurfaceSize(const Size(393, 1800));
  addTearDown(() => t.binding.setSurfaceSize(null));
  late _Server server;
  await t.pumpWidget(
    demoWrap(
      Scaffold(
        body: _withConnection(CrewGroupConfigSheet(device: _mac, group: group)),
      ),
      [_mac],
      overrides: [
        deviceAuthProvider.overrideWithValue(auth),
        permissionsProvider.overrideWithValue(FakePermissions()),
      ],
      transport: () => server = _Server(demoTransport()),
    ),
  );
  await settle(t);
  return server;
}

void main() {
  final group = parseCrewGroups(_fixture()['group_list']).first;

  test('the real group_list carries the defaults a new member starts from', () {
    expect(group.defaults.mode, 'edits');
    expect(group.defaults.engineKind, 'claude');
    expect(group.defaults.engineModel, 'opus-9');
    expect(group.defaults.authors, ['owner']);
    expect(
      parseCrewGroups(_fixture()['group_list']).last.defaults.mode,
      isNull,
    );
  });

  test('defaults go back as hostd reads them: a missing key is no default', () {
    expect(const GroupDefaults().toJson(), isEmpty);
    expect(
      const GroupDefaults(
        mode: 'ask',
        engineKind: 'claude',
        engineModel: '',
        authors: ['owner', 'member'],
      ).toJson(),
      {
        'mode': 'ask',
        'engine': {'kind': 'claude'},
        'authors': ['owner', 'member'],
      },
    );
    expect(GroupDefaults.tryParse({'mode': 'yolo', 'engine': 7}).mode, isNull);
    // A server before group config sends none.
    expect(CrewGroup.tryParse({'id': 'g', 'name': 'G'})!.defaults.mode, isNull);
  });

  testWidgets(
    'opening loads the instructions and the secret names, never a value',
    (t) async {
      await _open(t, (_) async => true, group);
      expect(find.text('Reports are in Portuguese.'), findsOneWidget);
      expect(find.text('GITHUB_TOKEN'), findsOneWidget);
    },
  );

  testWidgets('saving the instructions sends the text for that group', (
    t,
  ) async {
    final server = await _open(t, (_) async => true, group);
    await t.enterText(
      find.byKey(const Key('group-instructions')),
      'Use staging.',
    );
    await t.pump();
    await t.tap(find.byKey(const Key('group-instructions-save')));
    await settle(t);
    final sent = server.of('group_instructions_set');
    expect(sent, hasLength(1));
    expect(sent.single['args'], {'id': group.id, 'text': 'Use staging.'});
    expect(server.instructions, 'Use staging.');
  });

  testWidgets(
    'a refused Face ID sends no secret; after it the value goes out once',
    (t) async {
      var allow = false;
      final asked = <String>[];
      final server = await _open(t, (reason) async {
        asked.add(reason);
        return allow;
      }, group);
      await t.enterText(
        find.byKey(const Key('group-secret-name')),
        'STRIPE_KEY',
      );
      await t.enterText(
        find.byKey(const Key('group-secret-value')),
        'sk_live_abc',
      );
      await t.pump();
      await t.ensureVisible(find.byKey(const Key('group-secret-set')));
      await t.tap(find.byKey(const Key('group-secret-set')));
      await settle(t);
      expect(asked.single, contains('STRIPE_KEY'));
      expect(server.of('group_secret_set'), isEmpty);

      allow = true;
      await t.tap(find.byKey(const Key('group-secret-set')));
      await settle(t);
      final sent = server.of('group_secret_set');
      expect(sent, hasLength(1));
      expect(sent.single['args'], {
        'id': group.id,
        'key': 'STRIPE_KEY',
        'value': 'sk_live_abc',
      });
      expect(find.text('STRIPE_KEY'), findsOneWidget, reason: 'listed by name');
      expect(find.text('sk_live_abc'), findsNothing);
    },
  );

  testWidgets('a name an environment cannot hold is not sent', (t) async {
    final server = await _open(t, (_) async => true, group);
    await t.enterText(find.byKey(const Key('group-secret-name')), '1 bad');
    await t.enterText(find.byKey(const Key('group-secret-value')), 'v');
    await t.pump();
    final button = t.widget<FilledButton>(
      find.byKey(const Key('group-secret-set')),
    );
    expect(button.onPressed, isNull);
    expect(server.of('group_secret_set'), isEmpty);
  });

  testWidgets('removing a secret sends its name and drops it from the list', (
    t,
  ) async {
    final server = await _open(t, (_) async => true, group);
    await t.ensureVisible(find.byTooltip('Remove secret GITHUB_TOKEN'));
    await t.tap(find.byTooltip('Remove secret GITHUB_TOKEN'));
    await settle(t);
    expect(server.of('group_secret_delete').single['args'], {
      'id': group.id,
      'key': 'GITHUB_TOKEN',
    });
    expect(find.text('GITHUB_TOKEN'), findsNothing);
  });

  testWidgets('saving the defaults sends the mode, the model and the authors', (
    t,
  ) async {
    final server = await _open(t, (_) async => true, group);
    await t.enterText(find.byKey(const Key('group-default-model')), 'opus-10');
    await t.enterText(
      find.byKey(const Key('group-default-authors')),
      'owner, collaborator',
    );
    await t.pump();
    await t.ensureVisible(find.byKey(const Key('group-defaults-save')));
    await t.tap(find.byKey(const Key('group-defaults-save')));
    await settle(t);
    expect(server.of('group_defaults_set').single['args'], {
      'id': group.id,
      'defaults': {
        'mode': 'edits',
        'engine': {'kind': 'claude', 'model': 'opus-10'},
        'authors': ['owner', 'collaborator'],
      },
    });
  });

  testWidgets('an author kind hostd would refuse cannot be saved', (t) async {
    await _open(t, (_) async => true, group);
    await t.enterText(
      find.byKey(const Key('group-default-authors')),
      'everyone',
    );
    await t.pump();
    final button = t.widget<FilledButton>(
      find.byKey(const Key('group-defaults-save')),
    );
    expect(button.onPressed, isNull);
  });
}
