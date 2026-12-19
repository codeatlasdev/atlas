import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/session_field.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

// `session` of an automation (#1063): `fresh`, `continue`, or absent (as its crewmate). `crewmate_triggers_set` keeps a stored rule
// for a client that does not mention it, so an editor that shows the choice sends `null` to take it away.
Map<String, dynamic> _wire({String? session}) => {
  'id': 'a',
  'kind': {'type': 'schedule', 'cron': '0 9 * * *'},
  'enabled': true,
  'prompt': 'go',
  'session': ?session,
};

void main() {
  test('a rule the server sent goes back as it was', () {
    final t = Trigger.fromJson(_wire(session: 'continue'));
    expect(t.session, 'continue');
    expect(t.toJson()['session'], 'continue');
  });

  test('a build that never showed the choice sends nothing, so hostd keeps what it has', () {
    final t = Trigger.fromJson(_wire());
    expect(t.toJson().containsKey('session'), isFalse);
  });

  test('an editor that shows the choice sends null to clear a rule', () {
    final draft = AutomationDraft(Trigger.fromJson(_wire(session: 'continue')))
      ..sessionEnabled = true;
    addTearDown(draft.dispose);
    draft.session = null;
    final json = draft.toTrigger().toJson();
    expect(json.containsKey('session'), isTrue);
    expect(json['session'], isNull);
    draft.session = 'fresh';
    expect(draft.toTrigger().toJson()['session'], 'fresh');
  });

  testWidgets('the choice offers the crewmate\'s way, fresh and continue', (
    t,
  ) async {
    final draft = AutomationDraft(null)..sessionEnabled = true;
    addTearDown(draft.dispose);
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, set) =>
                SessionField(draft: draft, onChanged: () => set(() {})),
          ),
        ),
      ),
    );
    final l = AppLocalizations.of(t.element(find.byType(SessionField)));
    expect(find.text(l.mobile_crew_limits_session_inherit), findsOneWidget);
    await t.tap(find.text(l.mobile_crew_limits_session_continue));
    await t.pump();
    expect(draft.session, 'continue');
  });

  // One conversation per issue (#1323): only a GitHub automation has an issue or pull request, and only a server that has the
  // capability takes the word.
  Future<AppLocalizations> pumpField(
    WidgetTester t,
    AutomationDraft draft, {
    required bool subject,
  }) async {
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, set) => SessionField(
              draft: draft,
              subject: subject,
              onChanged: () => set(() {}),
            ),
          ),
        ),
      ),
    );
    return AppLocalizations.of(t.element(find.byType(SessionField)));
  }

  testWidgets(
    'a GitHub automation on a server that has it can choose one per issue',
    (t) async {
      final draft = AutomationDraft(null)
        ..sessionEnabled = true
        ..kind = AutomationKind.github;
      addTearDown(draft.dispose);
      final l = await pumpField(t, draft, subject: true);
      await t.tap(find.text(l.mobile_crew_limits_session_per_subject));
      await t.pump();
      expect(draft.session, 'per_subject');
      expect(draft.toTrigger().toJson()['session'], 'per_subject');
      expect(
        find.text(l.mobile_crew_limits_session_subject_hint),
        findsOneWidget,
      );
    },
  );

  testWidgets(
    'a schedule, or a server without it, never offers one per issue',
    (t) async {
      final schedule = AutomationDraft(null)..sessionEnabled = true;
      addTearDown(schedule.dispose);
      var l = await pumpField(t, schedule, subject: true);
      expect(find.text(l.mobile_crew_limits_session_per_subject), findsNothing);

      final github = AutomationDraft(null)
        ..sessionEnabled = true
        ..kind = AutomationKind.github;
      addTearDown(github.dispose);
      l = await pumpField(t, github, subject: false);
      expect(find.text(l.mobile_crew_limits_session_per_subject), findsNothing);
    },
  );
}
