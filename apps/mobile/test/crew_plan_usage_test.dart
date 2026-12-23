import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';

// Plan usage (#1267), read from what a real hostd answered (`testdata/crew/crew_plan_usage.json`, written by
// `crew_plan_usage_reads_each_account_and_never_makes_a_number_up` in crates/atlas-host).
Map<String, dynamic> _fx() => jsonDecode(
  File('../../testdata/crew/crew_plan_usage.json').readAsStringSync(),
) as Map<String, dynamic>;

void main() {
  test('the windows of each account are read as the server sent them', () {
    final work = parsePlanUsage(_fx())
        .singleWhere((r) => r.account == 'acc-000000000000');
    expect(work.label, 'Work Claude');
    expect(work.windows.map((w) => (w.name, w.usedPct)), [
      ('5h', 56),
      ('week', 85),
    ]);
    expect(work.windows.first.resetsAt, isNotNull);
  });

  test('a state the phone does not know shows no number', () {
    final raw = (_fx()['readings'] as List).cast<Map<String, dynamic>>();
    final row = Map<String, dynamic>.of(
      raw.firstWhere((r) => r['account'] == 'acc-000000000000'),
    )..['state'] = 'something_new';
    expect(PlanReading.fromJson(row).windows, isEmpty);
  });
}
