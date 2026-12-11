// Secrets as leases (R8, #705) on the phone: the lists carry each secret's delivery and state, never a value; the phone can
// revoke (a group's from the group sheet) and a server from before leases keeps working with names only. The replies are the
// ones the Rust serializer wrote (testdata/crew/crew_secrets.json, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::secrets`).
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
import 'package:atlas_mobile/features/crew/crew_secrets.dart';
import 'package:atlas_mobile/features/crew/list/crew_group_config_sheet.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';

const _mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

Map<String, dynamic> _fixture() =>
    jsonDecode(File('../../testdata/crew/crew_secrets.json').readAsStringSync())
        as Map<String, dynamic>;

Map<String, dynamic> _groups() =>
    jsonDecode(File('../../testdata/crew/crew_groups.json').readAsStringSync())
        as Map<String, dynamic>;

/// A crew server that lists the fixture's group secrets and remembers every command it is sent.
class _Server implements Transport {
  _Server(this._inner, {required this.withRows}) {
    _inner.incomingLines.listen(_lines.add, onDone: _lines.close);
  }
  final Transport _inner;
  final bool withRows;
  final _lines = StreamController<String>.broadcast();
  final sent = <Map<String, dynamic>>[];

  @override
  Stream<String> get incomingLines => _lines.stream;

  void _reply(Object? id, Object? data) =>
      _lines.add(jsonEncode({'id': id, 'ok': true, 'data': data}));

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    final cmd = req['cmd'] as String? ?? '';
    final args = (req['args'] as Map?)?.cast<String, dynamic>() ?? {};
    if (cmd.startsWith('group_') || cmd.startsWith('crew_secret')) {
      sent.add(req);
    }
    switch (cmd) {
      case 'group_instructions':
        _reply(req['id'], {'id': args['id'], 'text': ''});
      case 'group_secrets':
        final reply = Map<String, dynamic>.of(
          _fixture()['group_secrets'] as Map<String, dynamic>,
        );
        if (!withRows) reply.remove('secrets');
        _reply(req['id'], reply);
      case 'crew_secret_revoke':
        _reply(req['id'], <String, dynamic>{});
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

Future<_Server> _open(WidgetTester t, {required bool withRows}) async {
  await t.binding.setSurfaceSize(const Size(393, 1800));
  addTearDown(() => t.binding.setSurfaceSize(null));
  late _Server server;
  final group = parseCrewGroups(_groups()['group_list']).first;
  await t.pumpWidget(
    demoWrap(
      Scaffold(
        body: _withConnection(CrewGroupConfigSheet(device: _mac, group: group)),
      ),
      [_mac],
      overrides: [
        deviceAuthProvider.overrideWithValue((_) async => true),
        permissionsProvider.overrideWithValue(FakePermissions()),
      ],
      transport: () => server = _Server(demoTransport(), withRows: withRows),
    ),
  );
  await settle(t);
  return server;
}

void main() {
  test(
    'the real crewmate_secrets lists delivery and state, and the group apart',
    () {
      final s = parseCrewmateSecretRows(_fixture()['crewmate_secrets'])!;
      expect(
        [for (final r in s.own) (r.name, r.env, r.revoked)],
        [
          ('LEGACY_API_KEY', true, false),
          ('OLD_TOKEN', false, true),
          ('STRIPE_KEY', false, false),
        ],
      );
      expect(s.inherited.single.name, 'NPM_TOKEN');
      expect(s.inherited.single.scope, 'group');
      expect(s.inherited.single.allowPrint, isTrue);
      expect(jsonEncode(_fixture()), isNot(contains('Aa0001')));
    },
  );

  test(
    'a server from before leases sends no rows: names only, no controls',
    () {
      expect(parseSecretRows(null), isNull);
      expect(parseCrewmateSecretRows(<String, dynamic>{}), isNull);
      expect(_fixture()['group_secrets']['names'], ['NPM_TOKEN']);
    },
  );

  testWidgets('a group secret shows its delivery and the phone can revoke it', (
    t,
  ) async {
    final server = await _open(t, withRows: true);
    expect(find.text('NPM_TOKEN'), findsOneWidget);
    expect(find.textContaining('Lease'), findsOneWidget);
    expect(find.textContaining('May print'), findsOneWidget);
    await t.ensureVisible(
      find.byKey(const Key('group-secret-revoke-NPM_TOKEN')),
    );
    await t.tap(find.byKey(const Key('group-secret-revoke-NPM_TOKEN')));
    await settle(t);
    // Nothing is sent until the dialog says the value stays valid at its provider and the person confirms.
    expect(find.textContaining('rotate it there'), findsOneWidget);
    expect(server.sent.where((m) => m['cmd'] == 'crew_secret_revoke'), isEmpty);
    await t.tap(find.byKey(const Key('group-secret-revoke-confirm')));
    await settle(t);
    final sent = server.sent.where((m) => m['cmd'] == 'crew_secret_revoke');
    expect(sent.single['args'], {
      'group': parseCrewGroups(_groups()['group_list']).first.id,
      'name': 'NPM_TOKEN',
    });
  });

  testWidgets(
    'against a server without rows the list keeps names and no revoke',
    (t) async {
      await _open(t, withRows: false);
      expect(find.text('NPM_TOKEN'), findsOneWidget);
      expect(
        find.byKey(const Key('group-secret-revoke-NPM_TOKEN')),
        findsNothing,
      );
    },
  );
}
