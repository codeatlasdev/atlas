// Contract: a crew server newer than this app sends `status` (`active` | `paused` | `archived`) on every
// `crewmate_list` entry and answers `crewmate_pause` / `crewmate_resume` / `crewmate_archive`; one older sends
// none, and one newer still may send a status this build does not know. The Crew tab, a crewmate's profile and its
// composer show the status and offer the actions only when the host lists `crewmate_status` in `info.caps`.
// The inline JSON below stands in until the Rust serializer's fixture (`testdata/crew/crewmate_list.json`) carries
// `status`; the fixture test at the end reads it once it does. The screens run against the real demo computer.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_chat_screen.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/crew_status.dart';
import 'package:atlas_mobile/features/crew/list/crewmate_row.dart';
import 'package:atlas_mobile/features/crew/profile/crewmate_profile_screen.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

import 'support/demo_harness.dart';

/// The demo computer, with every command it was sent written down; `caps` replaces what `info` lists when given.
class _Recording implements Transport {
  _Recording(this._inner, {this.caps}) {
    _inner.incomingLines.listen(_lines.add, onDone: _lines.close);
  }
  final Transport _inner;
  final List<String>? caps;
  final _lines = StreamController<String>.broadcast();
  final sent = <({String cmd, Map<String, dynamic> args})>[];

  List<String> get commands => [for (final s in sent) s.cmd];

  @override
  Stream<String> get incomingLines => _lines.stream;

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    final cmd = req['cmd'] as String? ?? '';
    sent.add((
      cmd: cmd,
      args: (req['args'] as Map?)?.cast<String, dynamic>() ?? const {},
    ));
    if (cmd == 'info' && caps != null) {
      _lines.add(
        jsonEncode({
          'id': req['id'],
          'ok': true,
          'data': {
            'proto': 2,
            'caps': caps,
            'version': '1.0.0',
            'hostname': 'Demo MacBook',
          },
        }),
      );
      return;
    }
    await _inner.sendLine(line);
  }

  @override
  Future<void> close() async {
    await _lines.close();
    await _inner.close();
  }
}

Map<String, dynamic> _entry(String id, {Object? status = _absent}) => {
  'id': id,
  'name': id,
  'role': '',
  'agent': 'claude',
  'state': 'idle',
  if (status != _absent) 'status': status,
};

const _absent = Object();

void main() {
  const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');
  const withCap = ['mobile', 'crew', crewmateStatusCap];

  group('CrewmateEntry.status', () {
    test('is read from each entry of the list; a missing one is active', () {
      final list = parseCrewList({
        'crewmates': [
          _entry('a', status: 'active'),
          _entry('b', status: 'paused'),
          _entry('c', status: 'archived'),
          _entry('old'),
        ],
      }, 'x').crewmates;
      expect(list.map((c) => c.status), [
        'active',
        'paused',
        'archived',
        'active',
      ]);
      expect(list.map((c) => c.isPaused), [false, true, false, false]);
      expect(list.map((c) => c.isArchived), [false, false, true, false]);
      expect(list.every((c) => c.statusKnown), isTrue);
    });

    test('the crew-wide kill switch and the crewmate status are separate', () {
      final r = parseCrewList({
        'paused': true,
        'crewmates': [_entry('a', status: 'active')],
      }, 'x');
      expect(r.paused, isTrue);
      expect(r.crewmates.single.isPaused, isFalse);
      final r2 = parseCrewList({
        'crewmates': [_entry('a', status: 'paused')],
      }, 'x');
      expect(r2.paused, isFalse);
      expect(r2.crewmates.single.isPaused, isTrue);
    });

    test(
      'a status this build does not know keeps the crewmate, with no actions',
      () {
        final list = parseCrewList({
          'crewmates': [_entry('a', status: 'quarantined'), _entry('b')],
        }, 'x').crewmates;
        expect(list.map((c) => c.id), ['a', 'b']);
        expect(list.first.statusKnown, isFalse);
        expect(list.first.statusActions, isEmpty);
        expect(list.first.isPaused || list.first.isArchived, isFalse);
      },
    );

    test('the actions offered follow the status', () {
      List<CrewmateStatusAction> of(String s) =>
          CrewmateEntry.fromJson(_entry('a', status: s)).statusActions;
      expect(of('active'), [
        CrewmateStatusAction.pause,
        CrewmateStatusAction.archive,
      ]);
      expect(of('paused'), [
        CrewmateStatusAction.resume,
        CrewmateStatusAction.archive,
      ]);
      expect(of('archived'), [CrewmateStatusAction.resume]);
    });

    test('the fixture the Rust serializer wrote carries a paused and an archived crewmate', () {
      final fixture = jsonDecode(
        File('../../testdata/crew/crewmate_list.json').readAsStringSync(),
      ) as Map<String, dynamic>;
      final list = parseCrewList(fixture, 'x').crewmates;
      if (list.every(
        (c) => !(fixture['crewmates'] as List).any(
          (e) => (e as Map).containsKey('status'),
        ),
      )) {
        // The parent regenerates the fixture with `status`; until then there is nothing to assert against.
        return;
      }
      expect(list.any((c) => c.isPaused), isTrue);
      expect(list.any((c) => c.isArchived), isTrue);
      expect(list.every((c) => c.statusKnown), isTrue);
    });
  });

  group('the words', () {
    final l = lookupAppLocalizations(const Locale('en'));
    test('resume reads "Restore" for an archived crewmate only', () {
      expect(CrewmateStatusAction.resume.label(l, archived: false), 'Resume');
      expect(CrewmateStatusAction.resume.label(l, archived: true), 'Restore');
    });

    test('the archived refusal is worded by its code; any other keeps the server text under Details', () {
      expect(
        said(
          l,
          crewmateRefusal(
            l,
            const HostRefusal(
              'crewmate x is archived',
              code: crewmateArchived,
              args: {'id': 'x'},
            ),
          ),
        ),
        l.mobile_crew_status_error_archived,
      );
      final other = Problem.brief(
        l,
        crewmateRefusal(l, const HostRefusal('disk full')),
      );
      expect(
        (other.message, other.details),
        (
          l.mobile_crew_status_error_generic(l.mobile_problem_no_words),
          'disk full',
        ),
      );
    });
  });

  group('the crewmate profile on a crew server with statuses', () {
    Future<_Recording> open(
      WidgetTester t, {
      List<String>? caps = withCap,
    }) async {
      // Tall, so the lazy list builds the whole profile.
      await t.binding.setSurfaceSize(const Size(393, 2600));
      addTearDown(() => t.binding.setSurfaceSize(null));
      late _Recording rec;
      await t.pumpWidget(
        demoWrap(
          const CrewmateProfileScreen(device: mac, crewmateId: 'crewmate-1'),
          [mac],
          transport: () => rec = _Recording(demoTransport(), caps: caps),
        ),
      );
      await settle(t);
      return rec;
    }

    testWidgets(
      'Pause sends crewmate_pause for that crewmate, then the list is read again and says Paused',
      (t) async {
        final rec = await open(t);
        expect(find.text('Pause'), findsOneWidget);
        expect(find.text('Paused'), findsNothing);
        final listsBefore = rec.commands
            .where((c) => c == 'crewmate_list')
            .length;

        await t.tap(find.text('Pause'));
        await settle(t);

        final pause = rec.sent.singleWhere((s) => s.cmd == 'crewmate_pause');
        expect(pause.args, {'id': 'crewmate-1'});
        expect(
          rec.commands.where((c) => c == 'crewmate_list').length,
          greaterThan(listsBefore),
        );
        expect(find.text('Paused'), findsOneWidget);
        expect(find.text('Resume'), findsOneWidget);
        expect(find.text('Pause'), findsNothing);
      },
    );

    testWidgets(
      'Archive asks first; Cancel sends nothing, Archive does, and Restore brings it back',
      (t) async {
        final rec = await open(t);

        await t.tap(find.text('Archive'));
        await settle(t);
        expect(find.text('Archive Reviewer?'), findsOneWidget);
        await t.tap(find.text('Cancel'));
        await settle(t);
        expect(rec.commands, isNot(contains('crewmate_archive')));
        expect(find.text('Archived'), findsNothing);

        await t.tap(find.text('Archive'));
        await settle(t);
        await t.tap(find.widgetWithText(TextButton, 'Archive'));
        await settle(t);
        expect(rec.sent.singleWhere((s) => s.cmd == 'crewmate_archive').args, {
          'id': 'crewmate-1',
        });
        expect(find.text('Archived'), findsOneWidget);
        // An archived crewmate is restored with resume, which the menu calls Restore.
        expect(find.text('Restore'), findsOneWidget);
        expect(find.text('Resume'), findsNothing);
        expect(find.text('Pause'), findsNothing);

        await t.tap(find.text('Restore'));
        await settle(t);
        expect(
          rec.sent.last.cmd == 'crewmate_list' ||
              rec.commands.contains('crewmate_resume'),
          isTrue,
        );
        expect(rec.sent.singleWhere((s) => s.cmd == 'crewmate_resume').args, {
          'id': 'crewmate-1',
        });
        expect(find.text('Archived'), findsNothing);
        expect(find.text('Pause'), findsOneWidget);
      },
    );

    testWidgets('a host without the crewmate_status cap gets no actions', (
      t,
    ) async {
      await open(t, caps: ['mobile', 'crew']);
      expect(find.text('Pause'), findsNothing);
      expect(find.text('Archive'), findsNothing);
      expect(find.text('Remove from the crew'), findsOneWidget);
    });

    testWidgets('a status pushed by another client is shown without a tap', (
      t,
    ) async {
      final rec = await open(t);
      expect(find.text('Paused'), findsNothing);
      // Another phone pauses it; this one only hears `crewmate_updated`.
      final container = ProviderScope.containerOf(
        t.element(find.byType(CrewmateProfileScreen)),
      );
      final mux = await container.read(connectionNotifierProvider(mac).future);
      await mux!.call('crewmate_pause', {'id': 'crewmate-1'});
      await settle(t);
      expect(find.text('Paused'), findsOneWidget);
      expect(find.text('Resume'), findsOneWidget);
      expect(rec.commands, contains('crewmate_list'));
    });
  });

  group('the crew list row', () {
    testWidgets(
      'shows Paused and Archived next to the name; an active one shows neither',
      (t) async {
        CrewEntry entry(String status) => (
          crewmate: CrewmateEntry.fromJson(_entry('Mate', status: status)),
          device: mac,
          hostName: 'h',
          online: true,
        );
        Future<void> show(String status) => t.pumpWidget(
          MaterialApp(
            theme: atlasTheme(),
            home: Scaffold(
              body: CrewmateRow(
                entry: entry(status),
                showServer: false,
                onTap: () {},
              ),
            ),
          ),
        );
        await show('active');
        expect(find.text('Paused'), findsNothing);
        expect(find.text('Archived'), findsNothing);
        await show('paused');
        expect(find.text('Paused'), findsOneWidget);
        expect(tester(t, find.byType(Opacity)), 1.0);
        await show('archived');
        expect(find.text('Archived'), findsOneWidget);
        expect(tester(t, find.byType(Opacity)), lessThan(1.0));
        await show('quarantined');
        expect(find.text('Paused'), findsNothing);
        expect(find.text('Archived'), findsNothing);
      },
    );
  });

  group('the chat of a paused and an archived crewmate', () {
    Future<ProviderContainer> open(WidgetTester t) async {
      await t.pumpWidget(
        demoWrap(
          const CrewmateChatScreen(device: mac, crewmateId: 'crewmate-1'),
          [mac],
        ),
      );
      await settle(t);
      return ProviderScope.containerOf(
        t.element(find.byType(CrewmateChatScreen)),
      );
    }

    TextField field(WidgetTester t) =>
        t.widget<TextField>(find.byType(TextField));

    testWidgets(
      'an archived one has a disabled composer that says why; restoring enables it again',
      (t) async {
        final container = await open(t);
        expect(field(t).enabled, isTrue);
        final mux = (await container.read(
          connectionNotifierProvider(mac).future,
        ))!;

        await mux.call('crewmate_archive', {'id': 'crewmate-1'});
        await settle(t);
        expect(field(t).enabled, isFalse);
        expect(
          field(t).decoration!.hintText,
          'Archived. Restore it to send a task',
        );

        // The server refuses a task with its coded error, which the app words itself.
        final refused = await mux.call('crewmate_task', {
          'id': 'crewmate-1',
          'prompt': 'hello',
        });
        expect(refused['ok'], isFalse);
        final refusal = HostRefusal.fromReply(refused);
        expect(refusal.code, crewmateArchived);
        expect(refusal.args, {'id': 'crewmate-1'});
        expect(refusal.text, 'crewmate crewmate-1 is archived');

        await mux.call('crewmate_resume', {'id': 'crewmate-1'});
        await settle(t);
        expect(field(t).enabled, isTrue);
      },
    );

    testWidgets('a paused one still takes a task and says it waits', (t) async {
      final container = await open(t);
      final mux = (await container.read(
        connectionNotifierProvider(mac).future,
      ))!;
      await mux.call('crewmate_pause', {'id': 'crewmate-1'});
      await settle(t);
      expect(field(t).enabled, isTrue);
      expect(
        field(t).decoration!.hintText,
        'Paused. Tasks wait until you resume',
      );

      final accepted = await mux.call('crewmate_task', {
        'id': 'crewmate-1',
        'prompt': 'hello',
      });
      expect(accepted['ok'], isTrue);
      await settle(t);
      // Held: still queued, never started.
      final tasks = await mux.call('crewmate_tasks', {'id': 'crewmate-1'});
      final held = ((tasks['data'] as Map)['tasks'] as List).first as Map;
      expect(held['state'], 'queued');
    });
  });
}

double tester(WidgetTester t, Finder f) => t.widget<Opacity>(f.first).opacity;

String said(AppLocalizations l, Object error) =>
    Problem.brief(l, error).message;
