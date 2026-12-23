import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/task_notes.dart';

// Deliveries, causes and needs (#1221, #1229, #1233). The tasks are `crewmate_task_delivery.json`, hostd's own
// serialization (crates/atlas-host/src/crew/tests/payloads.rs, UPDATE_FIXTURES=1).
CrewmateTask _task(String key) {
  final f = jsonDecode(
    File('../../testdata/crew/crewmate_task_delivery.json').readAsStringSync(),
  ) as Map<String, dynamic>;
  return CrewmateTask.fromJson((f[key] as Map).cast<String, dynamic>());
}

void main() {
  final calls = <String>[];
  Widget app(CrewmateTask task) => ProviderScope(
    child: MaterialApp(
      theme: atlasTheme(),
      localizationsDelegates: atlasLocalizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      home: Scaffold(
        body: TaskNotes(
          task: task,
          device: const MacDevice(nodeId: 'd', name: 'Mac'),
          crewmateId: 'c1',
          crewmateName: 'Ana',
          onCall: (c, a) => calls.add('$c ${jsonEncode(a)}'),
        ),
      ),
    ),
  );
  setUp(calls.clear);

  testWidgets('a failed run says why, where, and whether the message arrived', (
    t,
  ) async {
    await t.pumpWidget(app(_task('failed')));
    expect(find.text('It hit the 30 minute limit.'), findsOneWidget);
    expect(
      find.text('Stopped at: Update the changelog (3 of 5)'),
      findsOneWidget,
    );
    expect(
      find.text(
        'Telegram: not delivered (the bot is blocked) · Push: not sent (no phone registered)',
      ),
      findsOneWidget,
    );
    // The phone edits no budget: it says where to.
    expect(find.text('Change this on the desktop.'), findsOneWidget);
    await t.tap(find.text('Send again'));
    expect(calls, ['crewmate_notify_again {"id":"c1","task":"task-ended-1"}']);
  });

  testWidgets('a tool that keeps being refused is one card the owner answers', (
    t,
  ) async {
    await t.pumpWidget(app(_task('needs')));
    expect(
      find.text(
        'Ana needs a sign-in to linear to use mcp__linear__list_issues.',
      ),
      findsOneWidget,
    );
    // A sign-in to an external server is the desktop's; the phone offers no button that leads nowhere.
    expect(find.text('Change this on the desktop.'), findsOneWidget);
    expect(find.text('Open settings'), findsNothing);
    await t.tap(find.text('Go on without it'));
    expect(calls, [
      'crew_task_unblock {"id":"c1","task":"task-needs-1","skip":true}',
    ]);
  });

  testWidgets(
    'a grant or a secret opens the crewmate, where the phone has both',
    (t) async {
      for (final kind in ['grant', 'secret']) {
        final task = CrewmateTask.fromJson({
          'id': 't',
          'ts': 0,
          'state': 'running',
          'needs': [
            {'kind': kind, 'what': 'linear', 'tool': 'x', 'times': 3, 'at': 0},
          ],
        });
        await t.pumpWidget(app(task));
        expect(find.text('Open settings'), findsOneWidget, reason: kind);
        expect(find.text('Change this on the desktop.'), findsNothing);
      }
    },
  );

  testWidgets('a quiet run says that nobody is told', (t) async {
    final task = CrewmateTask.fromJson({
      'id': 't',
      'ts': 0,
      'state': 'done',
      'outcome': 'quiet',
    });
    await t.pumpWidget(app(task));
    expect(find.text('Quiet run: nobody is told'), findsOneWidget);
  });

}
