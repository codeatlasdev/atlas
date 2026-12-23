import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/accounts/plan_usage_card.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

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

  test('a crewmate is warned only at 90% of the account it runs on', () {
    final readings = parsePlanUsage(_fx());
    expect(planHigh(readings, 'cm-ana'), isNull);
    final raw = _fx();
    ((raw['readings'] as List).first['windows'] as List)[1]['used_pct'] = 92;
    expect(planHigh(parsePlanUsage(raw), 'cm-ana'), 92);
    expect(planHigh(parsePlanUsage(raw), 'someone-else'), isNull);
  });

  test('the hold rule is sent only to a server that has it', () {
    final old = CrewSettings.fromJson({'short_replies': true});
    expect(old.toArgs().containsKey('plan_hold_pct'), isFalse);
    final off = CrewSettings.fromJson({'plan_hold_pct': null});
    expect(off.toArgs()['plan_hold_pct'], 0);
    final on = CrewSettings.fromJson({'plan_hold_pct': 80});
    expect(on.toArgs()['plan_hold_pct'], 80);
  });

  testWidgets('a stale reading says its age and why', (t) async {
    await initializeDateFormatting();
    final raw = _fx();
    final row = (raw['readings'] as List).first as Map;
    row['state'] = 'stale';
    row['reason'] = 'failed';
    const mac = MacDevice(nodeId: 'mac-1', name: 'Mac');
    await t.pumpWidget(
      ProviderScope(
        overrides: [
          planUsageProvider(mac)
              .overrideWith((ref) async => parsePlanUsage(raw)),
        ],
        child: MaterialApp(
          theme: atlasTheme(),
          localizationsDelegates: atlasLocalizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(body: PlanUsageCard(device: mac)),
        ),
      ),
    );
    await t.pumpAndSettle();
    expect(
      find.textContaining(RegExp(r'^Read .*\. The engine did not answer$')),
      findsOneWidget,
    );
  });
}
