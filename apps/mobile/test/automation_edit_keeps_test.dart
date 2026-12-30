import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor_sheet.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

// Regression (#1248): editing a webhook automation on the phone saved it as a schedule, losing its token; every other
// edit also dropped `tz`, `last_fired` and the fields the editor has no control for.

Map<String, dynamic> _fixture(String file, String id) =>
    ((jsonDecode(File('../../testdata/crew/$file').readAsStringSync())
                as Map)['triggers']
            as List)
        .cast<Map<String, dynamic>>()
        .firstWhere((t) => t['id'] == id);

Map<String, dynamic> _made(String id, Map<String, dynamic> kind) => {
  'id': id,
  'enabled': false,
  'prompt': 'Old.',
  'kind': kind,
};

// hostd has no fixture with a file, crewmate or service trigger: these follow the serde shape of `TriggerKind`.
final _cases = <String, Map<String, dynamic>>{
  'schedule': _fixture('trigger_limits.json', 'daily'),
  'interval': _fixture('trigger_limits.json', 'watch'),
  'webhook': _fixture('trigger_limits.json', 'hook'),
  'github': _fixture('trigger_workflow_events.json', 'broken-deploy'),
  'schedule the builder would respell': _made('s', {
    'type': 'schedule',
    'cron': '00 09 * * 1,2,3,4,5',
  }),
  'interval of 90 seconds': _made('i', {'type': 'interval', 'every_secs': 90}),
  'file': _made('f', {'type': 'file', 'path': '/src', 'glob': null}),
  'crewmate': _made('c', {
    'type': 'crewmate',
    'from_crewmate': 'Ana',
    'on': 'failed',
  }),
  'service': _made('v', {
    'type': 'service',
    'project_dir': '/p',
    'service': 'api',
    'on': 'recovered',
  }),
  'a kind from the future': _made('u', {
    'type': 'from_the_future',
    'token': 't',
  }),
};

/// The wire form as hostd reads it: an absent field, `null` and an off flag say the same; `next_fire` is computed.
Object? _norm(Object? v) => switch (v) {
  final Map<dynamic, dynamic> m => {
    for (final e in m.entries)
      if (e.value != null &&
          e.key != 'next_fire' &&
          !((e.key == 'quiet_ok' || e.key == 'read_only') && e.value == false))
        e.key: _norm(e.value),
  },
  final List<dynamic> l => [for (final x in l) _norm(x)],
  _ => v,
};

void main() {
  for (final MapEntry(:key, :value) in _cases.entries) {
    test('changing only the prompt of $key keeps everything else', () {
      final wire = <String, dynamic>{
        ...value,
        'last_fired': 1700000000,
        'a_newer_field': {'x': 1},
        'kind': <String, dynamic>{...value['kind'] as Map, 'a_newer_field': 2},
      };
      final draft = AutomationDraft(Trigger.fromJson(wire));
      addTearDown(draft.dispose);
      draft.prompt.text = 'New prompt.';
      expect(
        _norm(draft.toTrigger().toJson()),
        _norm({...wire, 'prompt': 'New prompt.'}),
      );
    });
  }

  test('an edited field of a kind keeps the ones the editor does not show', () {
    final draft = AutomationDraft(
      Trigger.fromJson(_cases['service']!..['kind']['a_newer_field'] = 2),
    );
    addTearDown(draft.dispose);
    draft.service.text = 'web';
    expect(draft.toTrigger().kind.toJson(), {
      'type': 'service',
      'project_dir': '/p',
      'service': 'web',
      'on': 'recovered',
      'a_newer_field': 2,
    });
  });

  testWidgets('a webhook shows its kind and offers no other', (t) async {
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Builder(
          builder: (context) => TextButton(
            onPressed: () => showAutomationEditor(
              context,
              existing: Trigger.fromJson(_cases['webhook']!),
              crewmateName: 'Ana',
            ),
            child: const Text('open'),
          ),
        ),
      ),
    );
    await t.tap(find.text('open'));
    await t.pumpAndSettle();
    expect(find.text('Webhook'), findsOneWidget);
    expect(find.textContaining('edited on the computer'), findsOneWidget);
    expect(find.byType(ChoiceChip), findsNothing);
  });
}
