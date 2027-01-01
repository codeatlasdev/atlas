// The chat of the demo computer in both languages, on a small phone, also at a large text size: nothing overflows
// and what can be done is on screen. Record with `flutter test --update-goldens test/chat_golden_test.dart`.

import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';

Future<void> _fonts() async {
  final flutter = Platform.environment['FLUTTER_ROOT']!;
  Future<void> load(String family, List<String> files) async {
    final loader = FontLoader(family);
    for (final f in files) {
      loader.addFont(
        Future.value(
          File('$flutter/bin/cache/artifacts/material_fonts/$f')
              .readAsBytesSync()
              .buffer
              .asByteData(),
        ),
      );
    }
    await loader.load();
  }

  // A style with no family is the phone's own font on a device, which a test would draw as black bars.
  for (final family in const ['Roboto', 'FlutterTest']) {
    await load(family, [
      'Roboto-Regular.ttf',
      'Roboto-Medium.ttf',
      'Roboto-Bold.ttf',
    ]);
  }
  await load('MaterialIcons', ['MaterialIcons-Regular.otf']);
}

void main() {
  setUpAll(_fonts);

  for (final (name, locale, scale) in const [
    ('en', Locale('en'), 1.0),
    ('pt', Locale('pt', 'BR'), 1.0),
    ('pt_large', Locale('pt', 'BR'), 2.0),
  ]) {
    testWidgets('a demo chat with a question_$name', (t) async {
      t.view.physicalSize = const Size(360, 700);
      t.view.devicePixelRatio = 1;
      addTearDown(t.view.reset);
      t.platformDispatcher.textScaleFactorTestValue = scale;
      addTearDown(t.platformDispatcher.clearAllTestValues);
      await t.pumpWidget(
        ProviderScope(
          overrides: [
            macStorageProvider.overrideWithValue(DemoStorage([demoDevice])),
            transportFactoryProvider.overrideWithValue(
              (_, _) async => demoTransport(),
            ),
            permissionsProvider.overrideWithValue(FakePermissions()),
          ],
          child: MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: atlasTheme(),
            builder: atlasGround,
            locale: locale,
            localizationsDelegates: atlasLocalizationsDelegates,
            supportedLocales: AppLocalizations.supportedLocales,
            home: ChatScreen.chat(
              device: demoDevice,
              conversation: 'demo-chat-coupon',
            ),
          ),
        ),
      );
      for (var i = 0; i < 15; i++) {
        await t.pump(const Duration(milliseconds: 100));
      }
      expect(t.takeException(), isNull);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/chat_demo_$name.png'),
      );
      await t.pumpWidget(const SizedBox());
      await t.pump(const Duration(seconds: 40));
    });
  }
}
