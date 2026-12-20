import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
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
    expect(a.failedConditions.first.why, contains('risk:low'));
    expect(a.failedConditions.last.why, contains('migrations/001.sql'));
  });

  testWidgets('the card says which condition did not hold', (t) async {
    final a = CrewmatePendingApproval.fromJson(fx);
    await t.pumpWidget(
      demoWrap(Scaffold(body: ApprovalHeldNotes(a)), const []),
    );
    await settle(t);
    expect(find.text('Held by policy rule merge-when-proven.'), findsOneWidget);
    expect(find.textContaining('Condition not met: labels.'), findsOneWidget);
    expect(find.textContaining('Condition not met: paths.'), findsOneWidget);
    expect(find.textContaining('migrations/001.sql'), findsOneWidget);
  });
}
