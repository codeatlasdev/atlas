// The list the app opens on: one row an agent with the last thing said, pinned ones as faces, one box to search
// or start a chat, and everything else in the drawer.
// Goldens: flutter test --update-goldens test/agents_home_test.dart

import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/home/home_screen.dart';
import 'package:atlas_mobile/features/settings/settings_screen.dart';
import 'package:atlas_mobile/main.dart';

import 'support/demo_harness.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

class _Storage extends MacStorage {
  _Storage() : super(storage: const FlutterSecureStorage());
  @override
  Future<List<MacDevice>> loadDevices() async => const [_mac];
  @override
  Future<String?> loadSecretKey() async => 'ab';
}

Map<String, Object?> _chat(
  String id,
  String title,
  String state,
  String last, {
  String? now,
  String? needs,
}) => {
  'id': 'chat:$id',
  'conversation': id,
  'kind': 'chat',
  'agent': 'claude',
  'title': title,
  'project': 'shop',
  'state': state,
  'last': last,
  'now': now,
  'needs': needs,
  // Five minutes ago whenever it runs, so the picture stays the same.
  'since_ms': DateTime.now().millisecondsSinceEpoch - 300000,
};

Map<String, Script> _computer() => {
  'info': (_) => const Answer({
    'proto': kAppProto,
    'caps': ['one_agent'],
    'scopes': ['read', 'act', 'approve'],
  }),
  'project_list': (_) => const Answer({'projects': <Object>[]}),
  'agent_status_all': (_) => const Answer({'panes': <String, Object?>{}}),
  'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
  'crew_servers': (_) => const Answer({'servers': <Object>[]}),
  'agents_overview': (_) => Answer({
    'rev': '1',
    'agents': [
      _chat(
        'a',
        'Welcome discount',
        'working',
        'Reading the price list',
        now: 'Running the tests',
      ),
      _chat('b', 'Release notes', 'idle', 'I wrote the notes for 1.4.'),
      _chat('c', 'Payments', 'done', 'The webhook is fixed.'),
    ],
  }),
};

Future<void> _launch(
  WidgetTester t, {
  Locale locale = const Locale('en'),
  double scale = 1,
}) async {
  t.view.devicePixelRatio = 1;
  t.view.physicalSize = const Size(390, 780);
  t.view.padding = const FakeViewPadding(top: 47, bottom: 34);
  t.view.viewPadding = const FakeViewPadding(top: 47, bottom: 34);
  addTearDown(t.view.reset);
  final router = buildRouter();
  addTearDown(router.dispose);
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(_Storage()),
        transportFactoryProvider.overrideWithValue(
          (_, _) async => ScriptedComputer(_computer()),
        ),
        onboardingSeenProvider.overrideWith((_) => true),
      ],
      child: MaterialApp.router(
        debugShowCheckedModeBanner: false,
        theme: atlasTheme(),
        locale: locale,
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        routerConfig: router,
        builder: (context, child) => MediaQuery(
          data: MediaQuery.of(context).copyWith(
            textScaler: TextScaler.linear(scale),
            disableAnimations: true,
          ),
          child: atlasGround(context, child),
        ),
      ),
    ),
  );
  await settle(t);
}

Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 40));
}

Finder _row(String title) =>
    find.ancestor(of: find.text(title), matching: find.byType(AgentRowTile));

Future<void> _fonts() async {
  final root =
      [
        Platform.environment['FLUTTER_ROOT'],
        '/opt/homebrew/share/flutter',
        '/usr/local/share/flutter',
        '${Platform.environment['HOME']}/.flutter',
      ].nonNulls.firstWhere(
        (c) => Directory('$c/bin/cache/artifacts/material_fonts').existsSync(),
        orElse: () => '',
      );
  if (root.isEmpty) return;
  for (final (family, file) in [
    ('MaterialIcons', 'MaterialIcons-Regular.otf'),
    ('Roboto', 'Roboto-Regular.ttf'),
    ('Roboto', 'Roboto-Medium.ttf'),
    ('Roboto', 'Roboto-Bold.ttf'),
  ]) {
    final bytes = File('$root/bin/cache/artifacts/material_fonts/$file')
        .readAsBytesSync();
    await (FontLoader(
      family,
    )..addFont(Future.value(bytes.buffer.asByteData()))).load();
  }
}

void main() {
  setUpAll(_fonts);
  setUp(() => FlutterSecureStorage.setMockInitialValues({}));

  testWidgets(
    'a row is its name and the last thing said, with no state words',
    (t) async {
      await _launch(t);
      expect(find.text('Running the tests'), findsOneWidget);
      expect(find.text('I wrote the notes for 1.4.'), findsOneWidget);
      for (final word in ['Working', 'Idle', 'Done', 'shop', 'claude']) {
        expect(find.textContaining(word), findsNothing, reason: word);
      }
      // Only the working one carries a mark.
      expect(find.byKey(const ValueKey('face-mark')), findsOneWidget);
      await _close(t);
    },
  );

  testWidgets('a long press pins an agent on top, and it stays pinned', (
    t,
  ) async {
    await _launch(t);
    await t.longPress(_row('Release notes'));
    await settle(t);
    expect(find.byType(PinnedFace), findsOneWidget);
    expect(_row('Release notes'), findsNothing);
    await _close(t);
    await _launch(t);
    expect(find.byType(PinnedFace), findsOneWidget);
    await t.longPress(find.byType(PinnedFace));
    await settle(t);
    expect(find.byType(PinnedFace), findsNothing);
    await _close(t);
  });

  testWidgets('the box narrows the list, and @ starts a chat', (t) async {
    await _launch(t);
    await t.enterText(find.byType(TextField), 'webhook');
    await settle(t);
    expect(_row('Payments'), findsOneWidget);
    expect(_row('Release notes'), findsNothing);
    await t.enterText(find.byType(TextField), 'zzz');
    await settle(t);
    expect(find.text('Nothing matches "zzz"'), findsOneWidget);
    await t.enterText(find.byType(TextField), '@');
    await settle(t);
    expect(find.byType(BottomSheet), findsOneWidget);
    await _close(t);
  });

  testWidgets('everything else is in the drawer', (t) async {
    await _launch(t);
    expect(find.byIcon(Icons.settings_outlined), findsNothing);
    for (final (label, screen) in [
      ('Projects', HomeScreen),
      ('Settings', SettingsScreen),
    ]) {
      await t.tap(find.byType(DrawerButton));
      await settle(t);
      await t.tap(find.widgetWithText(ListTile, label));
      await settle(t);
      expect(find.byType(screen), findsOneWidget, reason: label);
      await t.tap(find.byType(BackButton));
      await settle(t);
    }
    await _close(t);
  });

  for (final (name, locale, scale) in [
    ('en', const Locale('en'), 1.0),
    ('pt', const Locale('pt', 'BR'), 1.0),
    ('pt_large', const Locale('pt', 'BR'), 2.0),
  ]) {
    testWidgets('golden: $name', (t) async {
      await FlutterSecureStorage().write(
        key: 'atlas_mobile.pins',
        value: '["mac-1/chat:c"]',
      );
      await _launch(t, locale: locale, scale: scale);
      expect(t.takeException(), isNull);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/agents_home_$name.png'),
      );
      await _close(t);
    });
  }
}
