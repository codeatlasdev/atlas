import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

// Regression (1.0.2): on a Portuguese iPhone the camera, photos, Face ID and local network prompts were in
// English: only the dictation ones were translated. iOS takes each prompt from <language>.lproj/InfoPlist.strings
// and falls back to Info.plist without a word, so every reason has to be in both files.

Map<String, String> _strings(String language) => {
  for (final m
      in RegExp(
        r'^"(\w+)"\s*=\s*"((?:\\.|[^"\\])*)";',
        multiLine: true,
      ).allMatches(
        File('ios/Runner/$language.lproj/InfoPlist.strings').readAsStringSync(),
      ))
    m[1]!: m[2]!,
};

void main() {
  final reasons = {
    for (final m in RegExp(
      r'<key>(NS\w+UsageDescription)</key>\s*<string>([^<]*)</string>',
    ).allMatches(File('ios/Runner/Info.plist').readAsStringSync()))
      m[1]!: m[2]!,
  };

  test(
    'every permission reason of Info.plist is in English and Portuguese',
    () {
      expect(reasons, isNotEmpty);
      final en = _strings('en');
      final pt = _strings('pt');
      // One text in English, in two places: they must not drift apart.
      expect(en, reasons);
      expect(pt.keys.toSet(), reasons.keys.toSet());
      for (final key in reasons.keys) {
        expect(pt[key], isNot(en[key]), reason: '$key is not translated');
      }
    },
  );
}
