/// Golden screenshots: the note under a held merge that names the policy rule and each condition that did not hold, in
/// English and Portuguese, at the default text size and the largest accessibility size (the phone app is dark only).
library;

import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';

Widget _frame(CrewmatePendingApproval a, Locale locale) => RepaintBoundary(
  key: const ValueKey('frame'),
  child: ProviderScope(
    child: MaterialApp(
      theme: atlasTheme(),
      locale: locale,
      localizationsDelegates: atlasLocalizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      debugShowCheckedModeBanner: false,
      builder: atlasGround,
      home: Scaffold(
        body: Padding(
          padding: const EdgeInsets.all(16),
          child: Align(
            alignment: Alignment.topLeft,
            child: ApprovalHeldNotes(a),
          ),
        ),
      ),
    ),
  ),
);

void main() {
  final a = CrewmatePendingApproval.fromJson(
    (jsonDecode(
      File('../../testdata/crew/crew_approval_merge_conditions.json')
          .readAsStringSync(),
    ) as Map).cast<String, dynamic>(),
  );

  for (final (locale, scale, name) in [
    (const Locale('en'), 1.0, 'crew_merge_conditions_en'),
    (const Locale('pt', 'BR'), 1.0, 'crew_merge_conditions_pt'),
    (const Locale('en'), 3.1, 'crew_merge_conditions_en_xxxl'),
    (const Locale('pt', 'BR'), 3.1, 'crew_merge_conditions_pt_xxxl'),
  ]) {
    testWidgets(name, (t) async {
      t.platformDispatcher.textScaleFactorTestValue = scale;
      addTearDown(t.platformDispatcher.clearAllTestValues);
      await t.binding.setSurfaceSize(Size(393, scale > 1 ? 1500 : 260));
      await t.pumpWidget(_frame(a, locale));
      await t.pump();
      await expectLater(
        find.byKey(const ValueKey('frame')),
        matchesGoldenFile('goldens/$name.png'),
      );
    });
  }
}
