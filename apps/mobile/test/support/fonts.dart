/// The real fonts for goldens: with the test's own font every letter is a square.
library;

import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';

Future<void> loadFonts() async {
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
  Future<void> load(String family, List<String> files) async {
    final loader = FontLoader(family);
    for (final file in files) {
      final bytes = File('$root/bin/cache/artifacts/material_fonts/$file')
          .readAsBytesSync();
      loader.addFont(Future.value(bytes.buffer.asByteData()));
    }
    await loader.load();
  }

  await load('MaterialIcons', ['MaterialIcons-Regular.otf']);
  // Also for the families a test machine does not have and the styles that name none.
  for (final family in [
    'Roboto',
    'Menlo',
    'FlutterTest',
    'Ahem',
    'monospace',
  ]) {
    await load(family, [
      'Roboto-Regular.ttf',
      'Roboto-Medium.ttf',
      'Roboto-Bold.ttf',
    ]);
  }
}

/// The app's theme, its filled button naming the test's font: the theme gives that label a weight and no family (the
/// phone's own font on a device), which a test draws as black bars.
ThemeData goldenTheme() {
  final theme = atlasTheme();
  final style = theme.filledButtonTheme.style!;
  return theme.copyWith(
    filledButtonTheme: FilledButtonThemeData(
      style: style.copyWith(
        textStyle: WidgetStatePropertyAll(
          theme.textTheme.labelLarge!.copyWith(
            fontFamily: 'Roboto',
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    ),
  );
}
