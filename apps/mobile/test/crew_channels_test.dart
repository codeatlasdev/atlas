import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/chat/task_thread.dart';
import 'package:atlas_mobile/features/crew/ops/crew_settings_screen.dart';
import 'package:atlas_mobile/features/crew/profile/crewmate_profile_screen.dart';

import 'support/demo_harness.dart';

// Channels per person (#1315) on the phone: the escalation and quiet-hours rows of the crew settings, and Follow on a
// crewmate's profile and on a task. The replies are the ones hostd wrote (`testdata/crew/member_channels.json`, from
// `the_replies_a_phone_reads_for_escalation_quiet_hours_and_follows` in crates/atlas-host); the rest of the computer is the
// demo's, so the screens run as they do. Only the channels commands are answered here, and `member_prefs_set` keeps what it
// was given like hostd does.

const _mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

Map<String, dynamic> _fixture() => (jsonDecode(
  File('../../testdata/crew/member_channels.json').readAsStringSync(),
) as Map).cast<String, dynamic>();

/// The demo computer plus hostd's replies for channels per person. [asOwner] answers `member_prefs` as the owner's;
/// [channels] false is a server from before the capability; [membersReadable] false is a hostd that still keeps `member_list`
/// to the owner (a member's phone is then refused, as a server from before #1357 does); a server since #1357 lets every member read it.
class _Channels implements Transport {
  _Channels(
    this.inner, {
    required this.asOwner,
    this.channels = true,
    this.membersReadable = true,
  }) {
    _sub = inner.incomingLines.listen(_in.add);
    final fx = _fixture();
    _prefs = ((asOwner ? fx['owner_prefs'] : fx['member_prefs']) as Map)
        .cast<String, dynamic>();
    _policy = (fx['escalation_policy'] as Map).cast<String, dynamic>();
    _members = (fx['member_list'] as Map).cast<String, dynamic>();
  }
  final Transport inner;
  final bool asOwner;
  final bool channels;
  final bool membersReadable;
  final sent = <Map<String, dynamic>>[];
  final _in = StreamController<String>.broadcast();
  late final StreamSubscription<String> _sub;
  late Map<String, dynamic> _prefs;
  late final Map<String, dynamic> _policy;
  late final Map<String, dynamic> _members;

  @override
  Stream<String> get incomingLines => _in.stream;

  @override
  Future<void> close() async {
    // The demo computer first: it holds the timer a test may not leave behind. A broadcast controller's `close` only
    // completes once its listeners are gone, so it is not awaited.
    await inner.close();
    await _sub.cancel();
    unawaited(_in.close());
  }

  List<Map<String, dynamic>> calls(String cmd) => [
    for (final m in sent)
      if (m['cmd'] == cmd) (m['args'] as Map).cast<String, dynamic>(),
  ];

  Object? _answer(String cmd, Map<String, dynamic> args) {
    switch (cmd) {
      case 'info' when channels:
        return {
          'proto': kAppProto,
          'version': '1.5.0-alpha.32',
          'caps': ['mobile', 'crew', 'crewmate_status', 'crew_channels'],
        };
      case 'crew_policy_get' when channels:
        return {'rules': [], ..._policy};
      case 'member_list' when channels:
        return _members;
      case 'member_prefs' when channels:
        return _prefs;
      case 'member_prefs_set' when channels:
        if (args.containsKey('notify')) {
          _prefs = {..._prefs, 'notify': args['notify'] ?? <String, dynamic>{}};
        }
        if (args['follows'] != null) {
          _prefs = {..._prefs, 'follows': args['follows']};
        }
        return _prefs;
    }
    return null;
  }

  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    sent.add(m);
    // A server from before #1357 keeps who is who to the owner (hostd: `crew.member.forbidden`): a member's phone is refused.
    if (channels &&
        !asOwner &&
        !membersReadable &&
        m['cmd'] == 'member_list') {
      scheduleMicrotask(
        () => _in.add(
          jsonEncode({
            'id': m['id'],
            'ok': false,
            'error': 'only the owner can manage members and their devices: your role on this crew is operator',
          }),
        ),
      );
      return;
    }
    final data = _answer(
      m['cmd'] as String,
      ((m['args'] as Map?) ?? const {}).cast<String, dynamic>(),
    );
    if (data == null) return inner.sendLine(line);
    scheduleMicrotask(
      () => _in.add(jsonEncode({'id': m['id'], 'ok': true, 'data': data})),
    );
  }
}

late _Channels _computer;

Future<void> _pump(
  WidgetTester t,
  Widget screen, {
  bool asOwner = false,
  bool channels = true,
  bool membersReadable = true,
}) async {
  await t.binding.setSurfaceSize(const Size(393, 2400));
  addTearDown(() => t.binding.setSurfaceSize(null));
  await t.pumpWidget(
    demoWrap(
      screen,
      const [_mac],
      transport: () => _computer = _Channels(
        demoTransport(),
        asOwner: asOwner,
        channels: channels,
        membersReadable: membersReadable,
      ),
    ),
  );
  await settle(t);
}

Future<void> _unmount(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 1));
}

double _top(WidgetTester t, String text) =>
    t.getTopLeft(find.text(text).first).dy;

void main() {
  group('the crew settings', () {
    testWidgets(
      'Notifications come after Agents and models, in the desktop\'s words, with the escalation read and its order as hostd keeps it',
      (t) async {
        await _pump(t, const CrewSettingsScreen(device: _mac), asOwner: true);
        expect(find.text('Notifications and digests'), findsOneWidget);
        expect(find.text('Unanswered cards'), findsOneWidget);
        // After Permissions and Agents and models, as the desktop's sections are.
        expect(
          _top(t, 'Permissions') < _top(t, 'Agents and models') &&
              _top(t, 'Agents and models') <
                  _top(t, 'Notifications and digests') &&
              _top(t, 'Notifications and digests') <
                  _top(t, 'Unanswered cards'),
          isTrue,
        );
        expect(find.text('Pass unanswered cards on'), findsOneWidget);
        expect(find.text('Minutes before the next person'), findsOneWidget);
        expect(
          t.widget<Text>(find.byKey(const Key('crew-escalation-minutes'))).data,
          '15',
        );
        expect(find.text('Order they are asked in'), findsOneWidget);
        // Ana is asked first, then Vic; Vic has no channel, so a card passes over him.
        expect(_top(t, 'Ana') < _top(t, 'Vic'), isTrue);
        expect(find.text('Skipped: no channel linked'), findsOneWidget);
        expect(find.text('You are asked last.'), findsOneWidget);
        // A phone does not write the crew's policy.
        expect(
          t
              .widget<Switch>(find.byKey(const Key('crew-escalation-switch')))
              .onChanged,
          isNull,
        );
        expect(_computer.calls('crew_policy_set'), isEmpty);
        await _unmount(t);
      },
    );

    testWidgets(
      'a member\'s quiet hours turn off and on again without touching the follows, and say whose clock they are on',
      (t) async {
        await _pump(t, const CrewSettingsScreen(device: _mac));
        expect(find.text('Your quiet hours'), findsOneWidget);
        expect(find.text('22:00'), findsOneWidget);
        expect(find.text('07:00'), findsOneWidget);
        expect(
          find.text('Times are on the clock of America/Sao_Paulo.'),
          findsOneWidget,
        );

        await t.tap(find.byKey(const Key('crew-quiet-switch')));
        await settle(t);
        // Off goes back to the server's: `notify: null`, and nothing else is sent.
        expect(_computer.calls('member_prefs_set').last, {'notify': null});
        expect(find.byKey(const Key('crew-quiet-from')), findsNothing);

        await t.tap(find.byKey(const Key('crew-quiet-switch')));
        await settle(t);
        final on = _computer.calls('member_prefs_set').last;
        expect(on, {
          'notify': {
            'quiet_hours': {'from': '22:00', 'to': '07:00'},
          },
        });
        // No zone name on a phone: the card says whose clock the hours are on.
        expect(find.text('Times are on the clock of UTC.'), findsOneWidget);
        await _unmount(t);
      },
    );

    testWidgets(
      'the owner has no quiet hours of their own and follows nothing; the escalation is still shown',
      (t) async {
        await _pump(t, const CrewSettingsScreen(device: _mac), asOwner: true);
        expect(find.text('Pass unanswered cards on'), findsOneWidget);
        expect(find.text('Your quiet hours'), findsNothing);
        await _unmount(t);
      },
    );

    testWidgets(
      'a member of a server from before #1357 sees the wait but not the order: naming the people was the owner\'s to read',
      (t) async {
        await _pump(
          t,
          const CrewSettingsScreen(device: _mac),
          membersReadable: false,
        );
        expect(find.text('Pass unanswered cards on'), findsOneWidget);
        expect(
          t.widget<Text>(find.byKey(const Key('crew-escalation-minutes'))).data,
          '15',
        );
        expect(find.text('Order they are asked in'), findsNothing);
        expect(find.text('Ana'), findsNothing);
        // Their own quiet hours are there all the same.
        expect(find.text('Your quiet hours'), findsOneWidget);
        await _unmount(t);
      },
    );

    testWidgets(
      'a member sees the order by name, in order, read-only: every member may read the people since #1357',
      (t) async {
        await _pump(t, const CrewSettingsScreen(device: _mac));
        expect(find.text('Order they are asked in'), findsOneWidget);
        expect(_top(t, 'Ana') < _top(t, 'Vic'), isTrue);
        expect(find.text('Skipped: no channel linked'), findsOneWidget);
        expect(find.text('Your quiet hours'), findsOneWidget);
        await _unmount(t);
      },
    );

    testWidgets('a server from before channels shows no Notifications', (
      t,
    ) async {
      await _pump(t, const CrewSettingsScreen(device: _mac), channels: false);
      expect(find.text('Notifications and digests'), findsNothing);
      expect(find.text('Pass unanswered cards on'), findsNothing);
      await _unmount(t);
    });
  });

  group('follow', () {
    testWidgets(
      'a member follows a crewmate from its profile and stops again; what they followed before stays',
      (t) async {
        await _pump(
          t,
          const CrewmateProfileScreen(device: _mac, crewmateId: 'crewmate-1'),
        );
        await t.ensureVisible(find.text('Follow how it ends'));
        await t.tap(find.text('Follow how it ends'));
        await settle(t);
        expect(_computer.calls('member_prefs_set').last, {
          'follows': ['crewmate:c1', 'task:t1', 'crewmate:crewmate-1'],
        });
        expect(find.text('Stop following how it ends'), findsOneWidget);

        await t.tap(find.text('Stop following how it ends'));
        await settle(t);
        expect(_computer.calls('member_prefs_set').last, {
          'follows': ['crewmate:c1', 'task:t1'],
        });
        expect(find.text('Follow how it ends'), findsOneWidget);
        await _unmount(t);
      },
    );

    testWidgets('the owner\'s profile has no Follow', (t) async {
      await _pump(
        t,
        const CrewmateProfileScreen(device: _mac, crewmateId: 'crewmate-1'),
        asOwner: true,
      );
      expect(find.text('Follow how it ends'), findsNothing);
      await _unmount(t);
    });

    Widget pair(String state) => SingleChildScrollView(
      child: CrewmateTaskPair(
        task: CrewmateTask(
          id: 't1',
          ts: 1761213200,
          source: 'desktop',
          prompt: 'run the linter',
          state: state,
        ),
        crewmateId: 'crewmate-1',
        device: _mac,
        look: null,
        expanded: false,
        onToggle: () {},
      ),
    );

    testWidgets(
      'a task that has not ended has a menu with Follow, which toggles it; one already followed says so',
      (t) async {
        await _pump(t, pair('queued'));
        await t.tap(find.byKey(const Key('task-menu-t1')));
        await settle(t);
        // `task:t1` is in the fixture's follows already: the menu offers to stop.
        expect(find.text('Stop following how it ends'), findsOneWidget);
        await t.tap(find.text('Stop following how it ends'));
        await settle(t);
        expect(_computer.calls('member_prefs_set').last, {
          'follows': ['crewmate:c1'],
        });
        await t.tap(find.byKey(const Key('task-menu-t1')));
        await settle(t);
        expect(find.text('Follow how it ends'), findsOneWidget);
        await t.tap(find.text('Follow how it ends'));
        await settle(t);
        expect(_computer.calls('member_prefs_set').last, {
          'follows': ['crewmate:c1', 'task:t1'],
        });
        await _unmount(t);
      },
    );

    testWidgets(
      'a task that ended has no menu, and the owner\'s has none either',
      (t) async {
        await _pump(t, pair('done'));
        expect(find.byKey(const Key('task-menu-t1')), findsNothing);
        await _unmount(t);
        await _pump(t, pair('running'), asOwner: true);
        expect(find.byKey(const Key('task-menu-t1')), findsNothing);
        await _unmount(t);
      },
    );
  });
}
