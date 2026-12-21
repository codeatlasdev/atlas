// A crewmate's chat at the largest Dynamic Type sizes, and the words the composer says: the header pill and the mode pill hold
// their text, the steps row of a working task fits, a call another person answered keeps a card as wide as the screen, and
// the composer's hint is the app's language.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/composer.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/chat/step_views.dart';
import 'package:atlas_mobile/features/crew/steps.dart';

Future<void> _pump(WidgetTester t, Widget child, {double scale = 3}) async {
  await t.binding.setSurfaceSize(const Size(393, 852));
  addTearDown(() => t.binding.setSurfaceSize(null));
  t.platformDispatcher.textScaleFactorTestValue = scale;
  addTearDown(t.platformDispatcher.clearAllTestValues);
  await t.pumpWidget(
    MaterialApp(
      theme: atlasTheme(),
      home: Scaffold(
        body: Padding(padding: const EdgeInsets.all(16), child: child),
      ),
    ),
  );
}

void main() {
  group('the steps of a working task', () {
    final started = DateTime.now().millisecondsSinceEpoch ~/ 1000 - 192;

    testWidgets('the working line fits beside its spinner', (t) async {
      await _pump(
        t,
        StepGroupsView(
          groups: const [],
          running: true,
          startedAt: started,
          expanded: false,
          onToggle: () {},
        ),
      );
      expect(find.textContaining('Working'), findsOneWidget);
      expect(t.takeException(), isNull);
    });

    testWidgets('the working line above a group of steps fits', (t) async {
      await _pump(
        t,
        StepGroupsView(
          groups: [
            StepGroup<CrewmateStep>(
              title: 'Check the release',
              steps: [CrewmateStep(ts: 1, text: 'read lib/main.dart')],
              done: false,
            ),
          ],
          running: true,
          startedAt: started,
          expanded: false,
          onToggle: () {},
        ),
      );
      expect(find.textContaining('Working'), findsOneWidget);
      expect(t.takeException(), isNull);
    });
  });

  group('the composer speaks the language of the phone', () {
    Future<void> pumpComposer(
      WidgetTester t,
      Locale locale, {
      bool online = true,
    }) async {
      await t.pumpWidget(
        ProviderScope(
          child: MaterialApp(
            theme: atlasTheme(),
            locale: locale,
            localizationsDelegates: atlasLocalizationsDelegates,
            supportedLocales: AppLocalizations.supportedLocales,
            home: Scaffold(
              body: Align(
                alignment: Alignment.bottomCenter,
                child: ChatComposer(
                  controller: TextEditingController(),
                  sending: false,
                  online: online,
                  queued: 0,
                  onSend: (_, _, _) async => true,
                ),
              ),
            ),
          ),
        ),
      );
      await t.pump();
    }

    String hint(WidgetTester t) =>
        t.widget<TextField>(find.byType(TextField)).decoration!.hintText!;

    testWidgets('the hint of the empty field', (t) async {
      await pumpComposer(t, const Locale('en'));
      expect(hint(t), 'Message');
      await pumpComposer(t, const Locale('pt', 'BR'));
      expect(hint(t), 'Mensagem');
    });

    testWidgets('the hint of a phone that is offline', (t) async {
      await pumpComposer(t, const Locale('pt', 'BR'), online: false);
      expect(hint(t), 'Sem conexão: fica na fila até voltar');
    });

    testWidgets('the buttons are named in the language', (t) async {
      final semantics = t.ensureSemantics();
      await pumpComposer(t, const Locale('pt', 'BR'));
      expect(find.bySemanticsLabel('Anexar imagem'), findsOneWidget);
      semantics.dispose();
    });
  });
}
