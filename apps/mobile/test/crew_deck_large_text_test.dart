// The Crew tab's deck at the reader's text size (#1407): "2 aboard", the crew's state pill, each crewmate's name and state
// word and the Recruit label are never cut to "2 abo…" / "on…". At the largest sizes the header stacks and each crewmate
// gets a row of its own, where the words wrap; at the default size the strip of slots is unchanged.
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/list/crew_deck.dart';

CrewEntry _mate(String id, String name, String state) => (
  crewmate: CrewmateEntry.fromJson({
    'id': id,
    'name': name,
    'state': state,
    'agent': 'claude',
    'queued': 0,
  }),
  device: const MacDevice(nodeId: 'n', name: 'n'),
  hostName: 'h',
  online: true,
);

Future<void> _pump(
  WidgetTester t,
  List<CrewEntry> entries, {
  required double scale,
  required Locale locale,
  double width = 393,
}) async {
  await t.binding.setSurfaceSize(Size(width, 852));
  addTearDown(() => t.binding.setSurfaceSize(null));
  t.platformDispatcher.textScaleFactorTestValue = scale;
  addTearDown(t.platformDispatcher.clearAllTestValues);
  await t.pumpWidget(
    MaterialApp(
      theme: atlasTheme(),
      locale: locale,
      localizationsDelegates: atlasLocalizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      home: Scaffold(
        // In the app the deck sits in the tab's scroll view.
        body: SingleChildScrollView(
          child: CrewDeck(entries: entries, onOpen: (_) {}, onRecruit: () {}),
        ),
      ),
    ),
  );
  // Not pumpAndSettle: the working crewmate and the pill pulse for ever.
  await t.pump(const Duration(seconds: 1));
}

/// The texts of the deck the reader cannot read in full: cut with an ellipsis (or wrapped past their line limit).
List<String> _cut(WidgetTester t) => [
  for (final e
      in find
          .descendant(
            of: find.byType(CrewDeck),
            matching: find.byType(RichText),
          )
          .evaluate())
    if ((e.renderObject! as RenderParagraph).didExceedMaxLines)
      (e.renderObject! as RenderParagraph).text.toPlainText(),
];

void main() {
  final crew = [
    _mate('a', 'Bia', 'idle'),
    _mate('b', 'Ana', 'working'),
    _mate('c', 'Duda', 'needs_you'),
    _mate('d', 'Backend reviewer', 'working'),
  ];
  for (final (name, locale) in [
    ('English', const Locale('en')),
    ('pt-BR', const Locale('pt', 'BR')),
  ]) {
    // The test font (Ahem) is far wider than the app's own, so the default size is judged on the shots, not here.
    for (final scale in [2.0, 3.0]) {
      testWidgets('nothing is cut at ${scale}x text ($name)', (t) async {
        await _pump(t, crew, scale: scale, locale: locale);
        expect(_cut(t), isEmpty);
        expect(t.takeException(), isNull);
      });
    }
  }

  testWidgets('at the largest text the count sits above the state pill', (
    t,
  ) async {
    await _pump(t, crew, scale: 3.0, locale: const Locale('en'));
    final count = t.getRect(find.text('4 aboard'));
    final pill = t.getRect(find.textContaining('need'));
    expect(pill.top, greaterThanOrEqualTo(count.bottom));
  });

  testWidgets('at the default size the count and the pill share a line', (
    t,
  ) async {
    await _pump(t, crew, scale: 1.0, locale: const Locale('en'));
    final count = t.getRect(find.text('4 aboard'));
    final pill = t.getRect(find.textContaining('need'));
    expect(pill.center.dy, closeTo(count.center.dy, 4));
  });

  testWidgets('at a large text a long name and a state word wrap whole', (
    t,
  ) async {
    // 2.0x: the test font is far wider than the app's own, so at 3.0x even "trabalhando" would not fit a row.
    await _pump(t, crew, scale: 2.0, locale: const Locale('pt', 'BR'));
    // Every text is on screen: the rows may wrap, never reach past the right edge or break inside a word.
    for (final e
        in find
            .descendant(
              of: find.byType(CrewDeck),
              matching: find.byType(RichText),
            )
            .evaluate()) {
      final p = e.renderObject! as RenderParagraph;
      final box = p.localToGlobal(Offset.zero) & p.size;
      expect(box.right, lessThanOrEqualTo(393.5), reason: p.text.toPlainText());
      expect(
        p.getMinIntrinsicWidth(double.infinity),
        lessThanOrEqualTo(p.size.width + .5),
        reason: '${p.text.toPlainText()} breaks inside a word',
      );
    }
    expect(find.text('Backend reviewer'), findsOneWidget);
  });

  testWidgets('at the largest text a crewmate and Recruit still open', (
    t,
  ) async {
    final opened = <String>[];
    await t.binding.setSurfaceSize(const Size(393, 1400));
    addTearDown(() => t.binding.setSurfaceSize(null));
    t.platformDispatcher.textScaleFactorTestValue = 3.0;
    addTearDown(t.platformDispatcher.clearAllTestValues);
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: SingleChildScrollView(
            child: CrewDeck(
              entries: crew,
              onOpen: (e) => opened.add(e.crewmate.name),
              onRecruit: () => opened.add('recruit'),
            ),
          ),
        ),
      ),
    );
    await t.pump(const Duration(seconds: 1));
    await t.tap(find.text('Duda'));
    await t.tap(find.text('Recruit'));
    expect(opened, ['Duda', 'recruit']);
  });

  testWidgets('at the default size the crewmates stand in a strip', (t) async {
    await _pump(t, crew, scale: 1.0, locale: const Locale('en'));
    expect(t.getRect(find.text('Bia')).top, t.getRect(find.text('Ana')).top);
  });
}
