import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';

import 'support/demo_harness.dart';

// A merge held by a rule whose conditions did not hold, as hostd serializes it
// (testdata/crew/crew_approval_merge_conditions.json): the card names the rule and each condition that failed.
void main() {
  final fx = jsonDecode(
    File('../../testdata/crew/crew_approval_merge_conditions.json')
        .readAsStringSync(),
  ) as Map<String, dynamic>;

  test('the failed conditions are read from the rule', () {
    final a = CrewmatePendingApproval.fromJson(fx);
    expect(a.ruleId, 'merge-when-proven');
    expect(a.failedConditions.map((f) => f.condition), ['labels', 'paths']);
    expect(a.failedConditions.map((f) => f.code), [
      'label_missing',
      'path_changed',
    ]);
    expect(a.failedConditions.first.args, {'label': 'risk:low'});
    expect(a.failedConditions.last.args, {'path': 'migrations/001.sql'});
    expect(a.failedConditions.first.why, contains('risk:low'));
  });

  testWidgets('the card says which condition did not hold', (t) async {
    final a = CrewmatePendingApproval.fromJson(fx);
    await t.pumpWidget(
      demoWrap(Scaffold(body: ApprovalHeldNotes(a)), const []),
    );
    await settle(t);
    expect(
      find.text('Held by policy rule: Merge on evidence.'),
      findsOneWidget,
    );
    expect(
      find.text(
        'Condition not met: labels. The pull request lacks the label risk:low.',
      ),
      findsOneWidget,
    );
    expect(find.textContaining('Condition not met: paths.'), findsOneWidget);
    expect(find.textContaining('migrations/001.sql'), findsOneWidget);
  });

  testWidgets(
    'in Portuguese the card words the conditions from the codes, never from hostd\'s English',
    (t) async {
      final a = CrewmatePendingApproval.fromJson(fx);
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
      expect(
        find.text(
          'Condição não atendida: labels. O pull request não tem o rótulo risk:low.',
        ),
        findsOneWidget,
      );
      expect(
        find.textContaining('Condição não atendida: paths.'),
        findsOneWidget,
      );
      for (final f in a.failedConditions) {
        expect(find.textContaining(f.why), findsNothing);
      }
      expect(find.textContaining('Condition'), findsNothing);
    },
  );

  test('every code hostd sends has a message in both languages; an unknown one shows hostd\'s sentence', () {
    const codes = [
      'task_untrusted',
      'merge_admin',
      'merge_auto',
      'merge_graphql',
      'merge_unreadable',
      'pr_unreadable',
      'pr_no_head',
      'pr_not_open',
      'pr_head_moved',
      'checks_not_green',
      'checks_pending',
      'review_self',
      'review_missing',
      'review_by_author',
      'review_not_approved',
      'review_on_old_head',
      'label_missing',
      'path_changed',
      'path_changed_more',
    ];
    for (final locale in [const Locale('en'), const Locale('pt', 'BR')]) {
      final l = lookupAppLocalizations(locale);
      for (final code in codes) {
        final text = conditionDetail(
          l,
          FailedCondition(
            condition: 'x',
            code: code,
            args: const {
              'count': 4,
              'failing': ['gate', 'lint'],
            },
            why: 'ENGLISH',
          ),
        );
        expect(text, isNot('ENGLISH'), reason: code);
      }
      expect(
        conditionDetail(
          l,
          const FailedCondition(
            condition: 'x',
            code: 'from_the_future',
            args: {},
            why: 'hostd says so',
          ),
        ),
        'hostd says so',
      );
    }
  });
}
