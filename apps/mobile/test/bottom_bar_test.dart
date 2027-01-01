// Goldens: flutter test --update-goldens test/bottom_bar_test.dart
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/ui/bottom_bar.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/home/home_screen.dart';
import 'package:atlas_mobile/features/settings/settings_screen.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';
import 'package:atlas_mobile/main.dart';

import 'support/demo_harness.dart';

Future<void> _loadFonts() async {
  final root = [
    Platform.environment['FLUTTER_ROOT'],
    '/opt/homebrew/share/flutter',
    '/usr/local/share/flutter',
    '${Platform.environment['HOME']}/.flutter',
  ].nonNulls.firstWhere(
    (c) => Directory('$c/bin/cache/artifacts/material_fonts').existsSync(),
    orElse: () => '',
  );
  if (root.isEmpty) return;
  final fonts = '$root/bin/cache/artifacts/material_fonts';
  for (final (family, file) in [
    ('MaterialIcons', 'MaterialIcons-Regular.otf'),
    ('Roboto', 'Roboto-Regular.ttf'),
    ('Roboto', 'Roboto-Medium.ttf'),
    ('Roboto', 'Roboto-Bold.ttf'),
  ]) {
    await (FontLoader(family)..addFont(
          Future.value(
            File('$fonts/$file').readAsBytesSync().buffer.asByteData(),
          ),
        ))
        .load();
  }
}

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

/// The app's real routes and shell on a phone of [width] with the demo computer.
Future<void> _launch(
  WidgetTester t, {
  double width = 390,
  double scale = 1,
  Locale locale = const Locale('en'),
}) async {
  t.view.devicePixelRatio = 1;
  t.view.physicalSize = Size(width, 780);
  t.view.padding = const FakeViewPadding(top: 47, bottom: 34);
  t.view.viewPadding = const FakeViewPadding(top: 47, bottom: 34);
  addTearDown(t.view.reset);
  final router = buildRouter();
  addTearDown(router.dispose);
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage([_mac])),
        transportFactoryProvider.overrideWithValue(
          (_, _) async => demoTransport(),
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
  await _calm(t);
}

/// Lets the screen load, then closes the sheet the demo computer may bring up.
Future<void> _calm(WidgetTester t) async {
  await settle(t);
  final sheet = find.byType(BottomSheet);
  if (sheet.evaluate().isNotEmpty) {
    Navigator.of(t.element(sheet.first)).pop();
    await settle(t);
  }
}

Finder get _bar => find.byType(AtlasBottomBar);
Finder _tab(AtlasTab tab) =>
    find.descendant(of: _bar, matching: find.byType(InkResponse)).at(tab.index);

void main() {
  setUpAll(_loadFonts);
  setUp(() => FlutterSecureStorage.setMockInitialValues({}));

  testWidgets('the app opens on Agents; Settings is a gear, not a tab', (
    t,
  ) async {
    await _launch(t);
    expect(AtlasTab.values.map((e) => e.name), ['agents', 'projects', 'inbox']);
    expect(t.widget<AtlasBottomBar>(_bar).currentIndex, AtlasTab.agents.index);
    final corner = <Offset>[];
    for (final tab in AtlasTab.values) {
      await t.tap(_tab(tab));
      await _calm(t);
      expect(
        find.byType(SettingsButton).hitTestable(),
        findsOneWidget,
        reason: tab.name,
      );
      corner.add(t.getCenter(find.byType(SettingsButton).hitTestable()));
    }
    expect(corner.toSet(), hasLength(1), reason: 'one corner on every tab');
    await t.tap(find.byType(SettingsButton).hitTestable());
    await settle(t);
    expect(find.byType(SettingsScreen), findsOneWidget);
    expect(_bar, findsNothing);
    await t.tap(find.byType(BackButton));
    await settle(t);
    expect(_bar, findsOneWidget);
  });

  testWidgets('the screens end above the bar, which fills the bottom edge', (
    t,
  ) async {
    await _launch(t);
    await t.tap(_tab(AtlasTab.projects));
    await _calm(t);
    final bar = t.getRect(_bar);
    expect(bar.left, 0);
    expect(bar.right, 390);
    expect(bar.bottom, 780);
    expect(bar.height, AtlasBottomBar.minHeight + 34);
    expect(t.getRect(find.byType(HomeScreen)).bottom, bar.top);
  });

  for (final width in [320.0, 390.0]) {
    for (final scale in [1.0, 2.0]) {
      for (final (lang, locale) in [
        ('en', const Locale('en')),
        ('pt', const Locale('pt', 'BR')),
      ]) {
        final name = '${lang}_${width.toInt()}_${(scale * 100).toInt()}';
        testWidgets('golden: $name', (t) async {
          await _launch(t, width: width, scale: scale, locale: locale);
          final l = lookupAppLocalizations(locale);
          for (final label in [
            l.mobile_agents_tab_title,
            l.mobile_chat_tab_projects,
            l.mobile_ui_floating_tab_bar_inbox,
          ]) {
            final text = find.descendant(of: _bar, matching: find.text(label));
            // Whole on its line, or not written at all: never shrunk or cut.
            if (text.evaluate().isNotEmpty) {
              final p = t.renderObject<RenderParagraph>(
                find.descendant(of: text, matching: find.byType(RichText)),
              );
              expect(p.didExceedMaxLines, isFalse, reason: label);
              expect(t.getSize(text).width, lessThanOrEqualTo(width / 3));
            }
            expect(
              find.bySemanticsLabel(RegExp('^$label')),
              findsWidgets,
              reason: 'the name reaches a screen reader',
            );
          }
          expect(t.takeException(), isNull);
          // The bar alone: what is behind it says how long ago, by the clock.
          await expectLater(
            _bar,
            matchesGoldenFile('goldens/tabs_$name.png'),
          );
        });
      }
    }
  }
}
