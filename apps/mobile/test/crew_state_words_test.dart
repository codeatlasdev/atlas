// State words are labels of their own, so they follow the style guides' sentence case (i18n/style): the first word
// capitalized, the rest lowercase, in every language and everywhere a state is named. #1410 saw "Precisa de você"
// next to "trabalhando" in one list.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/list/crew_deck.dart';

bool _sentenceCase(String s) {
  final first = s.characters.first;
  final rest = s.substring(first.length);
  return first == first.toUpperCase() &&
      first != first.toLowerCase() &&
      rest == rest.toLowerCase();
}

void main() {
  for (final (name, locale) in [
    ('English', const Locale('en')),
    ('pt-BR', const Locale('pt', 'BR')),
  ]) {
    testWidgets('every crewmate state reads in sentence case ($name)', (
      t,
    ) async {
      await t.pumpWidget(
        MaterialApp(
          theme: atlasTheme(),
          locale: locale,
          localizationsDelegates: atlasLocalizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(
            body: Column(
              children: [for (final s in CrewState.values) StateDot(state: s)],
            ),
          ),
        ),
      );
      final shown = [
        for (final s in CrewState.values)
          t
              .widgetList<Text>(
                find.descendant(
                  of: find.byWidgetPredicate(
                    (w) => w is StateDot && w.state == s,
                  ),
                  matching: find.byType(Text),
                ),
              )
              .single
              .data!,
      ];
      expect(shown.toSet(), hasLength(CrewState.values.length));
      for (final word in shown) {
        expect(_sentenceCase(word), isTrue, reason: '"$word" in $name');
      }
    });

    testWidgets('every agent state reads in sentence case ($name)', (t) async {
      late AppLocalizations l;
      await t.pumpWidget(
        MaterialApp(
          locale: locale,
          localizationsDelegates: atlasLocalizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Builder(
            builder: (context) {
              l = context.l10n;
              return const SizedBox();
            },
          ),
        ),
      );
      for (final state in ['working', 'blocked', 'waiting', 'done', 'idle']) {
        final word = agentStateLabel(l, state);
        expect(_sentenceCase(word), isTrue, reason: '"$word" in $name');
      }
    });
  }
}
