import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';
import 'package:atlas_mobile/features/crew/chat/composer.dart';
import 'package:atlas_mobile/features/crew/widgets/read_only_chip.dart';

import 'support/fake_permissions.dart';

// Read-only tasks (#1243). The task is `crewmate_task_read_only.json`, the real serialization of a finished read-only task that
// hostd refused two calls (crates/atlas-host/src/crew/tests/payloads.rs, UPDATE_FIXTURES=1).
Map<String, dynamic> _fixture() => jsonDecode(
  File('../../testdata/crew/crewmate_task_read_only.json').readAsStringSync(),
) as Map<String, dynamic>;

CrewmateTask _task(String key) =>
    CrewmateTask.fromJson((_fixture()[key] as Map).cast<String, dynamic>());

Widget _app(Widget child) => ProviderScope(
  overrides: [permissionsProvider.overrideWithValue(FakePermissions())],
  child: MaterialApp(
    theme: atlasTheme(),
    home: Scaffold(
      body: Align(alignment: Alignment.bottomCenter, child: child),
    ),
  ),
);

void main() {
  group('the contract: what the real serializer wrote', () {
    test('a read-only task says so and how many calls were refused', () {
      final t = _task('task');
      expect(t.readOnly, isTrue);
      expect(t.readOnlyRefused, 2);
      expect(t.state, 'done');
    });

    test('a task from a server that does not know the fields is a task like any other', () {
      final t = _task('plain');
      expect(t.readOnly, isFalse);
      expect(t.readOnlyRefused, 0);
    });

    test('an automation keeps read_only through parse and save, and says false when it is not', () {
      final daily = Trigger.fromJson({
        'id': 'daily',
        'kind': {'type': 'interval', 'every_secs': 3600},
        'enabled': true,
        'prompt': 'p',
        'read_only': true,
      });
      expect(daily.limits.readOnly, isTrue);
      expect(daily.toJson()['read_only'], isTrue);
      final plain = Trigger.fromJson({
        'id': 'plain',
        'kind': {'type': 'interval', 'every_secs': 3600},
        'enabled': true,
        'prompt': 'p',
      });
      // hostd keeps what an editor does not name, so a cleared flag is an explicit false.
      expect(plain.toJson()['read_only'], isFalse);
    });
  });

  group('the composer switch', () {
    testWidgets('makes the next message read-only and goes back off after it', (
      t,
    ) async {
      final sent = <bool>[];
      final controller = TextEditingController(text: 'which PRs are stuck');
      await t.pumpWidget(
        _app(
          ChatComposer(
            controller: controller,
            sending: false,
            online: true,
            queued: 0,
            onSend:
                (
                  List<PendingImage> images,
                  bool dictated,
                  bool readOnly,
                ) async {
                  sent.add(readOnly);
                  controller.clear();
                  return true;
                },
          ),
        ),
      );
      final chip = find.byKey(const ValueKey('read-only-switch'));
      expect(chip, findsOneWidget);
      await t.tap(chip);
      await t.pump();
      final sem = t.getSemantics(chip);
      expect(sem.label, 'Read-only');
      expect(sem.hint, contains('hostd refuses every call'));
      expect(t.widget<FilterChip>(chip).selected, isTrue);
      controller.text = 'look';
      await t.pump();
      await t.tap(find.bySemanticsLabel('Send'));
      await t.pump();
      controller.text = 'now change it';
      await t.pump();
      await t.tap(find.bySemanticsLabel('Send'));
      await t.pump();
      expect(sent, [true, false]);
    });
  });

  group('the chip and the card', () {
    testWidgets('the chip names the state', (t) async {
      await t.pumpWidget(_app(const ReadOnlyChip()));
      expect(find.text('Read-only'), findsOneWidget);
    });

    testWidgets(
      'the card says how many calls were refused and runs again only when pressed',
      (t) async {
        var again = 0;
        await t.pumpWidget(
          _app(ReadOnlyRefusedCard(refused: 2, onRunAgain: () => again++)),
        );
        expect(find.textContaining('refused it 2 calls'), findsOneWidget);
        expect(again, 0);
        await t.tap(find.text('Run again with changes allowed'));
        expect(again, 1);
      },
    );
  });
}
