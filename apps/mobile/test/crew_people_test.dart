import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/components.dart' show AtlasCard;
import 'package:atlas_mobile/core/ui/floating_tab_bar.dart';
import 'package:atlas_mobile/features/crew/ops/crew_settings_screen.dart';
import 'package:atlas_mobile/features/crew/people/crew_people_screen.dart';

import 'support/demo_harness.dart';

// The People screen of a crew server (#1314) over the REAL replies of hostd (written by its serializer:
// `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::members`, read from testdata/crew): who is listed, what is offered
// to the owner and to a member, and what each button sends. Only the transport is a fake; it records every command.

Map<String, dynamic> _fixture(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

const _server = MacDevice(nodeId: 'srv-1', name: 'north');

/// A crew server that answers `info`, `member_list` and the People commands, and keeps what it was asked.
class _Server implements Transport {
  _Server({
    required this.list,
    this.caps = const ['crew_people', 'crew_invites'],
  });
  Map<String, dynamic> list;
  List<String> caps;
  List<Map<String, dynamic>> invites = [];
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
    final data = switch (cmd) {
      'info' => {'proto': kAppProto, 'caps': caps, 'version': '1.5.0-alpha.32'},
      'member_list' => list,
      'crew_settings_get' => {
        'short_replies': false,
        'default_approval': 'ask',
        'allow_bypass': true,
      },
      'invite_list' => {'invites': invites},
      'invite_renew' => {'link': 'atlas://crew/join#fresh', 'code': 'ABC'},
      _ => <String, Object?>{},
    };
    scheduleMicrotask(
      () => _in.add(jsonEncode({'id': m['id'], 'ok': true, 'data': data})),
    );
  }

  List<String> sent(String cmd) => [
    for (final c in calls)
      if (c.cmd == cmd) jsonEncode(c.args),
  ];
}

Future<void> _open(
  WidgetTester t,
  _Server server, {
  Future<void> Function(BuildContext, {required MacDevice device})? openInvite,
}) async {
  await t.binding.setSurfaceSize(const Size(393, 1400));
  await t.pumpWidget(
    demoWrap(
      CrewPeopleScreen(
        device: _server,
        serverName: 'north',
        openInvite: openInvite ?? (_, {required device}) async {},
      ),
      [_server],
      transport: () => server,
    ),
  );
  await settle(t);
}

Future<void> _confirm(WidgetTester t) async {
  await t.tap(find.byKey(const Key('people-confirm')));
  await settle(t);
}

void main() {
  group('the replies of hostd', () {
    test('the owner sees everyone with their devices, the owner first', () {
      final p = CrewPeople.parse(
        _fixture('member_list_people.json')['as_owner'],
      )!;
      expect(p.isOwner, isTrue);
      expect(p.ordered.map((m) => m.name), ['Owner', 'Ana', 'Vi']);
      final ana = p.members.firstWhere((m) => m.name == 'Ana');
      expect(ana.githubLogin, 'octocat');
      expect(ana.role, CrewRole.operator);
      expect(ana.devices!.map((d) => d.nodeId), ['node-a']);
      expect(p.members.firstWhere((m) => m.name == 'Vi').lastActive, isNull);
      expect(p.roles.map((r) => r.role), [
        CrewRole.owner,
        CrewRole.operator,
        CrewRole.viewer,
      ]);
    });

    test('an owner who named themselves is shown by their name', () {
      final raw = _fixture('member_list_people.json')['as_owner'] as Map;
      Person owner(Map entry) => CrewPeople.parse({
        ...raw,
        'members': [entry, ...(raw['members'] as List).skip(1)],
      })!.members.first;
      final placeholder = (raw['members'] as List).first as Map;
      expect(owner(placeholder).unnamedOwner, isTrue);
      // The named owner's record has created_at 0 too: only `named` tells them apart.
      final named = owner({
        ...placeholder,
        'name': 'Dani Costa',
        'named': true,
      });
      expect(named.createdAt, 0);
      expect(named.unnamedOwner, isFalse);
    });

    test('a member sees their own entry first and only their own devices', () {
      final p = CrewPeople.parse(
        _fixture('member_list_people.json')['as_member'],
      )!;
      expect(p.isOwner, isFalse);
      expect(p.myRole, CrewRole.operator);
      expect(p.ordered.map((m) => m.name), ['Ana', 'Owner', 'Vi']);
      // "Not shown" is not "none": the other people carry no `devices` at all.
      expect(p.ordered[0].devices, hasLength(1));
      expect(p.ordered[1].devices, isNull);
      expect(p.ordered[2].devices, isNull);
      expect(p.canRevoke(p.ordered[0]), isTrue);
      expect(p.canRevoke(p.ordered[2]), isFalse);
    });

    test(
      'someone who left is still named, and what is not a list is refused',
      () {
        final p = CrewPeople.parse(_fixture('member_list_former.json'))!;
        expect(p.members.map((m) => m.id), ['owner']);
        expect(p.nameOf('m-aaaaaaaa'), 'Ana');
        expect(p.nameOf('m-ffffffff'), isNull);
        expect(CrewPeople.parse(<String, dynamic>{}), isNull);
        expect(CrewPeople.parse({'me': 'owner', 'members': []}), isNull);
      },
    );
  });

  group('the screen', () {
    testWidgets(
      'the owner reads both members, their devices, one pending invite and what each role can do',
      (t) async {
        final s =
            _Server(
                list:
                    _fixture('member_list_people.json')['as_owner']
                        as Map<String, dynamic>,
              )
              ..invites = [
                {
                  'id': 'i-1',
                  'role': 'operator',
                  'name': 'Luan',
                  'created_at': 1,
                  'expires_at':
                      DateTime.now().millisecondsSinceEpoch ~/ 1000 + 7200,
                  'created_by': 'owner',
                  'state': 'pending',
                },
              ];
        await _open(t, s);
        for (final name in ['Owner', 'Ana', 'Vi']) {
          expect(find.text(name), findsWidgets);
        }
        expect(find.textContaining('GitHub: octocat'), findsOneWidget);
        // The owner has no GitHub login on record either: two people say so.
        expect(
          find.textContaining('No GitHub login: no trailer on pull requests'),
          findsNWidgets(2),
        );
        expect(find.text("Ana's phone"), findsOneWidget);
        expect(find.text('Invite for Luan'), findsOneWidget);
        expect(find.text('Copy link'), findsOneWidget);
        // Roles are changed on the computer: the phone says so and offers no picker.
        expect(
          find.text('Change a role or remove someone on the computer.'),
          findsOneWidget,
        );
        await t.scrollUntilVisible(
          find.text('What each role can do'),
          400,
          scrollable: find.byType(Scrollable).first,
        );
        expect(
          find.textContaining('Can: see crewmates, tasks and the audit'),
          findsOneWidget,
        );
        expect(s.sent('invite_list'), hasLength(1));
        await t.pumpWidget(const SizedBox());
      },
    );

    testWidgets(
      'a member: their own entry first, read-only, their devices, Leave, Invite someone off with the reason',
      (t) async {
        final s = _Server(
          list:
              _fixture('member_list_people.json')['as_member']
                  as Map<String, dynamic>,
        );
        await _open(t, s);
        final ana = t.getTopLeft(find.text('Ana').first).dy;
        expect(ana, lessThan(t.getTopLeft(find.text('Owner').first).dy));
        expect(find.byKey(const Key('people-revoke-node-a')), findsOneWidget);
        expect(find.byKey(const Key('people-leave')), findsOneWidget);
        // Only their own device can be given back.
        expect(find.textContaining('Revoke'), findsNWidgets(1));
        final invite = t.widget<FilledButton>(
          find.byKey(const Key('people-invite')),
        );
        expect(invite.onPressed, isNull);
        expect(
          find.text('Only the owner of north can change this.'),
          findsOneWidget,
        );
        // The owner's pending invites are not asked for and not shown.
        expect(s.sent('invite_list'), isEmpty);
        expect(find.text('Pending invites'), findsNothing);
        await t.pumpWidget(const SizedBox());
      },
    );

    testWidgets('revoking a device asks first and sends that device', (
      t,
    ) async {
      final s = _Server(
        list:
            _fixture('member_list_people.json')['as_member']
                as Map<String, dynamic>,
      );
      await _open(t, s);
      await t.tap(find.byKey(const Key('people-revoke-node-a')));
      await settle(t);
      expect(find.text("Revoke Ana's phone?"), findsOneWidget);
      await t.tap(find.text('Cancel'));
      await settle(t);
      expect(s.sent('member_device_revoke'), isEmpty);
      await t.tap(find.byKey(const Key('people-revoke-node-a')));
      await settle(t);
      await _confirm(t);
      expect(s.sent('member_device_revoke'), ['{"node_id":"node-a"}']);
      await t.pumpWidget(const SizedBox());
    });

    testWidgets(
      'leaving asks first, sends member_leave and closes the screen',
      (t) async {
        final s = _Server(
          list:
              _fixture('member_list_people.json')['as_member']
                  as Map<String, dynamic>,
        );
        await _open(t, s);
        await t.tap(find.byKey(const Key('people-leave')));
        await settle(t);
        expect(find.text('Leave north?'), findsOneWidget);
        await _confirm(t);
        expect(s.sent('member_leave'), hasLength(1));
        await t.pumpWidget(const SizedBox());
      },
    );

    testWidgets(
      'only the owner on the server: why add someone, and the button opens the invite sheet',
      (t) async {
        final one =
            _fixture('member_list_people.json')['as_owner']
                as Map<String, dynamic>;
        final s = _Server(
          list: {
            ...one,
            'active': false,
            'members': [(one['members'] as List).first],
          },
        );
        var opened = 0;
        await _open(t, s, openInvite: (_, {required device}) async => opened++);
        expect(find.textContaining('Only you are on north'), findsOneWidget);
        await t.tap(find.byKey(const Key('people-invite')));
        await settle(t);
        expect(opened, 1);
        await t.pumpWidget(const SizedBox());
      },
    );

    testWidgets(
      'Copy link renews the invite so the link it had stops working',
      (t) async {
        final s =
            _Server(
                list:
                    _fixture('member_list_people.json')['as_owner']
                        as Map<String, dynamic>,
              )
              ..invites = [
                {
                  'id': 'i-1',
                  'role': 'viewer',
                  'created_at': 1,
                  'expires_at':
                      DateTime.now().millisecondsSinceEpoch ~/ 1000 + 90000,
                  'created_by': 'owner',
                  'state': 'pending',
                },
              ];
        // The clipboard of the test binding: what Copy link put there.
        var copied = '';
        t.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          SystemChannels.platform,
          (call) async {
            if (call.method == 'Clipboard.setData') {
              copied = (call.arguments as Map)['text'] as String;
            }
            return null;
          },
        );
        addTearDown(
          () => t.binding.defaultBinaryMessenger.setMockMethodCallHandler(
            SystemChannels.platform,
            null,
          ),
        );
        await _open(t, s);
        await t.scrollUntilVisible(
          find.byKey(const Key('people-copy-i-1')),
          300,
          scrollable: find.byType(Scrollable).first,
        );
        await t.tap(find.byKey(const Key('people-copy-i-1')));
        await settle(t);

        expect(s.sent('invite_renew'), ['{"id":"i-1"}']);
        expect(copied, 'atlas://crew/join#fresh');
        expect(
          find.text(
            'Link copied. The link this invite had before no longer works.',
          ),
          findsOneWidget,
        );
        await t.pumpWidget(const SizedBox());
      },
    );

    testWidgets(
      'a server too old to list people says so and sends no member command',
      (t) async {
        final s = _Server(list: const {}, caps: const ['crew']);
        await _open(t, s);
        expect(find.text('This server cannot list people yet'), findsOneWidget);
        expect(s.sent('member_list'), isEmpty);
        await t.pumpWidget(const SizedBox());
      },
    );

    testWidgets(
      'an Operator sees the crew settings off, with who can change them; the owner sees them on',
      (t) async {
        Future<void> open(Map<String, dynamic> list) async {
          await t.binding.setSurfaceSize(const Size(393, 1400));
          await t.pumpWidget(
            demoWrap(const CrewSettingsScreen(device: _server), [
              _server,
            ], transport: () => _Server(list: list)),
          );
          await settle(t);
        }

        final fixture = _fixture('member_list_people.json');
        await open(fixture['as_member'] as Map<String, dynamic>);
        expect(
          find.byKey(const Key('crew-settings-owner-only')),
          findsOneWidget,
        );
        expect(
          find.text('Only the owner of north can change this.'),
          findsOneWidget,
        );
        expect(
          t
              .widget<Switch>(find.byKey(const Key('crew-allow-bypass')))
              .onChanged,
          isNull,
        );
        await t.pumpWidget(const SizedBox());

        await open(fixture['as_owner'] as Map<String, dynamic>);
        expect(find.byKey(const Key('crew-settings-owner-only')), findsNothing);
        expect(
          t
              .widget<Switch>(find.byKey(const Key('crew-allow-bypass')))
              .onChanged,
          isNotNull,
        );
        // People is the section after the top of the page, on the phone as on the desktop.
        expect(find.byKey(const Key('crew-settings-people')), findsOneWidget);
        await t.pumpWidget(const SizedBox());
      },
    );
  });

  group('under the floating tab bar', () {
    // The tab bar floats over every screen pushed inside a tab (it hides only under a sheet): the end of the list has to
    // scroll clear of it, or the last role card is read through the bar.
    testWidgets('the last role card scrolls above the bar', (t) async {
      final s = _Server(
        list:
            _fixture('member_list_people.json')['as_owner']
                as Map<String, dynamic>,
      );
      await _open(t, s);
      await t.binding.setSurfaceSize(const Size(393, 700));
      await settle(t);
      final position = t
          .state<ScrollableState>(find.byType(Scrollable).first)
          .position;
      // A lazy list learns its real length as it builds: jump until the end stops moving.
      for (var i = 0; i < 4; i++) {
        position.jumpTo(position.maxScrollExtent);
        await settle(t);
      }
      final bottom = t.getBottomLeft(find.byType(AtlasCard).last).dy;
      expect(
        bottom,
        lessThanOrEqualTo(700 - kFloatingBarScrollPad),
        reason: 'the last card ends under the floating bar',
      );
      await t.pumpWidget(const SizedBox());
    });
  });

  group('at the largest text size', () {
    // Dynamic type at its largest: the name of a person is a whole word per line, never a column of two letters squeezed
    // between the avatar and the role chips.
    testWidgets('a name stays on one line beside its chips', (t) async {
      t.platformDispatcher.textScaleFactorTestValue = 3;
      addTearDown(t.platformDispatcher.clearAllTestValues);
      final s = _Server(
        list:
            _fixture('member_list_people.json')['as_owner']
                as Map<String, dynamic>,
      );
      await _open(t, s);
      // The owner is first and always built: its name and its chip both say "Owner", neither may wrap.
      final owners = find.text('Owner');
      expect(owners, findsNWidgets(2));
      for (final e in owners.evaluate()) {
        expect(
          t.getSize(find.byWidget(e.widget)).height,
          lessThan(3 * 16 * 1.6),
          reason: 'the name or its chip wraps letter by letter',
        );
      }
      await t.pumpWidget(const SizedBox());
    });
  });
}
