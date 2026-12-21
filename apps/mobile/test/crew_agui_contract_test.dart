// Contract: the phone's AG-UI models parse the REAL replies of hostd (`crew_agui_get`, `crew_agui_engine_get`),
// written by its serializer from a real daemon, never by hand:
//   UPDATE_FIXTURES=1 cargo test -p atlas-host --lib -- crew::tests::agui_outbound crew::tests::agui_inbound
// The widgets read the same fixtures, so a field renamed on the host breaks here, not on a phone.
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/ops/agui_card.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/ops/crew_settings_screen.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

Map<String, dynamic> _fixture(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

void main() {
  const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

  group('crew_agui_get — the real reply', () {
    final e = AguiEndpoint.fromJson(_fixture('crew_agui_get.json'));

    test('a running endpoint has its address and its live tokens', () {
      expect(e.addr, '127.0.0.1:4780');
      expect(e.tokens, hasLength(2));
      final t = e.tokens.first;
      expect(t.name, 'dash');
      expect(t.prefix, startsWith('atlas_agui_'));
      expect(t.canAct, isTrue);
      expect(t.trusted, isTrue);
      expect(t.lastUsed, isNull);
      expect(t.forEndUsers, isFalse);
    });

    test('an app\'s token for end users says each person\'s limits', () {
      final t = e.tokens.last;
      expect(t.name, 'Koatla');
      expect(t.forEndUsers, isTrue);
      expect((t.endUserStreams, t.endUserRuns), (2, 10));
    });

    test('an endpoint that is off has no address, and revoked tokens are not listed', () {
      final j = _fixture('crew_agui_get.json');
      (j['listener'] as Map)['running'] = false;
      for (final t in j['tokens'] as List) {
        t['revoked'] = true;
      }
      final off = AguiEndpoint.fromJson(j);
      expect(off.addr, isNull);
      expect(off.tokens, isEmpty);
    });
  });

  group('crew_agui_engine_get — the real reply', () {
    test(
      'the host and how the last run went, never the address or a credential',
      () {
        final j = _fixture('crew_agui_engine.json');
        final e = AguiEngine.fromJson(j);
        expect(e.host, '127.0.0.1');
        expect(e.ok, isTrue);
        expect(e.code, 'ok');
      },
    );

    test('a crewmate with no address yet has no host', () {
      final e = AguiEngine.fromJson({'configured': false, 'error': 'x'});
      expect(e.host, isNull);
      expect(e.ok, isNull);
    });
  });

  Future<void> pump(
    WidgetTester t,
    Widget child,
    List<Override> overrides,
  ) async {
    await t.binding.setSurfaceSize(const Size(393, 852));
    addTearDown(() => t.binding.setSurfaceSize(null));
    await t.pumpWidget(const SizedBox()); // a fresh app per call
    await t.pumpWidget(
      ProviderScope(
        overrides: overrides,
        child: MaterialApp(
          theme: atlasTheme(),
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(body: SingleChildScrollView(child: child)),
        ),
      ),
    );
    await t.pump();
  }

  testWidgets(
    'the settings card shows where the endpoint listens and each token, and nothing on a server without AG-UI',
    (t) async {
      await pump(t, const AguiCard(device: mac), [
        aguiProvider(mac).overrideWith(
          (_) async => AguiEndpoint.fromJson(_fixture('crew_agui_get.json')),
        ),
      ]);
      expect(find.text('Listening on 127.0.0.1:4780'), findsOneWidget);
      expect(find.byKey(const Key('agui-token-token-fixture')), findsOneWidget);
      expect(find.textContaining('Watch and drive'), findsNWidgets(2));
      expect(find.text('Revoke'), findsNWidgets(2));
      // The app's token for end users says what each person may do.
      expect(
        find.text('End users · 2 streams, 10 runs an hour each'),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('agui-end-users-token-fixture-end-users')),
        findsOneWidget,
      );

      await pump(t, const AguiCard(device: mac), [
        aguiProvider(mac).overrideWith((_) async => null),
      ]);
      expect(find.byKey(const Key('agui-card')), findsNothing);
    },
  );

  // At the largest text the button would leave a token's name a few letters of width ("dashbo|ard"): it goes under the text.
  for (final scale in [1.0, 2.0, 3.1]) {
    testWidgets('a token row keeps its name whole at text scale $scale', (
      t,
    ) async {
      t.platformDispatcher.textScaleFactorTestValue = scale;
      addTearDown(t.platformDispatcher.clearAllTestValues);
      await pump(t, const AguiCard(device: mac), [
        aguiProvider(mac).overrideWith(
          (_) async => AguiEndpoint.fromJson(_fixture('crew_agui_get.json')),
        ),
      ]);
      final name = find.descendant(
        of: find.byKey(const Key('agui-token-token-fixture-end-users')),
        matching: find.text('Koatla'),
      );
      final box = t.getSize(name);
      final line = (TextPainter(
        text: TextSpan(
          text: 'Koatla',
          style: Theme.of(t.element(name)).textTheme.bodyLarge,
        ),
        textDirection: TextDirection.ltr,
        textScaler: TextScaler.linear(scale),
      )..layout()).size;
      expect(
        box.height,
        lessThanOrEqualTo(line.height + 1),
        reason: 'the name is on one line, not broken letter by letter',
      );
      expect(t.takeException(), isNull);
    });
  }

  testWidgets('revoking asks first, and Cancel revokes nothing', (t) async {
    await pump(t, const AguiCard(device: mac), [
      aguiProvider(mac).overrideWith(
        (_) async => AguiEndpoint.fromJson(_fixture('crew_agui_get.json')),
      ),
    ]);
    await t.tap(find.byKey(const Key('agui-revoke-token-fixture')));
    await t.pumpAndSettle();
    expect(find.textContaining('cut off at once'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await t.pumpAndSettle();
    expect(find.byKey(const Key('agui-token-token-fixture')), findsOneWidget);
  });

  testWidgets(
    'the profile row of a remote agent names its host and how its last run went',
    (t) async {
      await pump(t, const AguiAgentRow(device: mac, crewmateId: 'c1'), [
        aguiEngineProvider((device: mac, crewmateId: 'c1')).overrideWith(
          (_) async => AguiEngine.fromJson(_fixture('crew_agui_engine.json')),
        ),
      ]);
      expect(find.text('127.0.0.1 · last run ok'), findsOneWidget);

      await pump(t, const AguiAgentRow(device: mac, crewmateId: 'c2'), [
        aguiEngineProvider((device: mac, crewmateId: 'c2')).overrideWith(
          (_) async => const AguiEngine(
            host: 'a.example.com',
            ok: false,
            code: 'unreachable',
          ),
        ),
      ]);
      expect(
        find.text('a.example.com · last run failed: unreachable'),
        findsOneWidget,
      );
    },
  );

  testWidgets(
    'Crew settings has the AG-UI card on a server that has AG-UI and none on one that does not',
    (t) async {
      await t.binding.setSurfaceSize(const Size(393, 852));
      addTearDown(() => t.binding.setSurfaceSize(null));
      Future<void> screen(AguiEndpoint? endpoint) async {
        await t.pumpWidget(const SizedBox());
        await t.pumpWidget(
          ProviderScope(
            overrides: [
              aguiProvider(mac).overrideWith((_) async => endpoint),
              crewSettingsProvider(mac).overrideWith(
                (_) async => const CrewSettings(shortReplies: true),
              ),
            ],
            child: MaterialApp(
              theme: atlasTheme(),
              localizationsDelegates: AppLocalizations.localizationsDelegates,
              supportedLocales: AppLocalizations.supportedLocales,
              home: const CrewSettingsScreen(device: mac),
            ),
          ),
        );
        await t.pump();
        await t.pump(const Duration(milliseconds: 300));
      }

      await screen(AguiEndpoint.fromJson(_fixture('crew_agui_get.json')));
      await t.scrollUntilVisible(
        find.byKey(const Key('agui-card')),
        200,
        scrollable: find.byType(Scrollable).first,
      );
      expect(find.byKey(const Key('agui-card')), findsOneWidget);

      await screen(null);
      expect(find.byKey(const Key('agui-card')), findsNothing);
    },
  );
}
