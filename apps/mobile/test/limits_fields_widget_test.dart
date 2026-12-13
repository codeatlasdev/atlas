import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/limits_fields.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/start_gate.rs): `watch` carries
// `max_queued: 2`, `plain` none.
Trigger _trigger(String id) => Trigger.fromJson(
  (((jsonDecode(
                File('../../testdata/crew/trigger_limits.json')
                    .readAsStringSync(),
              ) as Map)['triggers']
              as List)
          .cast<Map<String, dynamic>>())
      .firstWhere((j) => j['id'] == id),
);

void main() {
  AutomationDraft? draft;

  Future<void> pump(WidgetTester t, AutomationDraft d) async {
    // The same draft is shown again after its kind changes: it is disposed once.
    if (!identical(draft, d)) addTearDown(d.dispose);
    draft = d;
    await t.binding.setSurfaceSize(const Size(393, 852));
    addTearDown(() => t.binding.setSurfaceSize(null));
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, setState) => SingleChildScrollView(
              child: LimitsFields(draft: d, onChanged: () => setState(() {})),
            ),
          ),
        ),
      ),
    );
  }

  Finder queued() => find.widgetWithText(TextField, '2');

  testWidgets(
    'the field shows the limit and typing or clearing it is what is saved',
    (t) async {
      await pump(t, AutomationDraft(_trigger('watch')));
      expect(queued(), findsOneWidget);

      await t.enterText(queued(), '4');
      expect(draft!.toTrigger().toJson()['max_queued'], 4);

      await t.enterText(find.widgetWithText(TextField, '4'), '');
      expect(draft!.toTrigger().toJson()['max_queued'], isNull);
    },
  );

  testWidgets('an empty field names the default of the kind', (t) async {
    final l = lookupAppLocalizations(const Locale('en'));
    await pump(t, AutomationDraft(_trigger('plain')));
    // `plain` is an interval: one run may wait.
    expect(find.text(l.mobile_crew_limits_queued_default_one), findsOneWidget);
    expect(find.text(l.mobile_crew_limits_queued_default_none), findsNothing);

    draft!.kind = AutomationKind.github;
    await t.pumpWidget(const SizedBox());
    await pump(t, draft!);
    expect(find.text(l.mobile_crew_limits_queued_default_none), findsOneWidget);

    draft!.kind = AutomationKind.crewmate;
    await t.pumpWidget(const SizedBox());
    await pump(t, draft!);
    expect(find.text(l.mobile_crew_limits_queued_default_one), findsOneWidget);

    // A schedule that runs every missed occurrence has no limit by default.
    draft!
      ..kind = AutomationKind.schedule
      ..missed = MissedPolicy.catchUp;
    await t.pumpWidget(const SizedBox());
    await pump(t, draft!);
    expect(find.text(l.mobile_crew_limits_queued_default_none), findsOneWidget);
  });
}
