import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';

/// The notes of a call held by `rule`, on a phone set to Portuguese.
Future<void> held(WidgetTester t, Map<String, dynamic> rule) async {
  final a = CrewmatePendingApproval.fromJson({
    'req': 'r1',
    'pane_key': 'crew:c1:t1',
    'rule': rule,
  });
  await t.pumpWidget(
    ProviderScope(
      child: MaterialApp(
        theme: atlasTheme(),
        locale: const Locale('pt', 'BR'),
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(body: ApprovalHeldNotes(a)),
      ),
    ),
  );
  await t.pump();
}

// hostd sends the rules it ships in English: the phone words them by id. The list is the one hostd's own test writes.
void main() {
  final shipped = (jsonDecode(
    File('../../testdata/crew/crew_default_rules.json').readAsStringSync(),
  ) as List).cast<Map<String, dynamic>>();

  testWidgets('every shipped rule is shown in the phone language', (t) async {
    for (final rule in shipped) {
      await held(t, rule);
      expect(
        find.textContaining(rule['label'] as String),
        findsNothing,
        reason: rule['id'] as String,
      );
      expect(find.textContaining(rule['reason'] as String), findsNothing);
      expect(find.textContaining(rule['id'] as String), findsNothing);
      expect(find.byType(Text), findsNWidgets(2));
    }
  });

  testWidgets('a rule the owner wrote is shown as he wrote it', (t) async {
    await held(t, {
      'id': 'no-prod',
      'label': 'Never deploy production',
      'reason': 'people deploy',
    });
    expect(find.textContaining('Never deploy production'), findsOneWidget);
    expect(find.text('people deploy'), findsOneWidget);
  });
}
