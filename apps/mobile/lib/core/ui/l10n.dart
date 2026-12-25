/// The app's translated text: `context.l10n.some_key`, from the one catalog in `i18n/messages` (the `mobile`
/// surface; `scripts/mobile-check.ts` writes the ARB files and `flutter pub get` the class). English and
/// Brazilian Portuguese; the phone's language picks.
library;

import 'dart:ui' show PlatformDispatcher;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/l10n/app_localizations.dart';

export 'package:atlas_mobile/l10n/app_localizations.dart';

/// What `MaterialApp` needs: the app's messages plus the Material widgets' own (back tooltip, dates).
const List<LocalizationsDelegate<dynamic>> atlasLocalizationsDelegates = [
  AppLocalizations.delegate,
  ...GlobalMaterialLocalizations.delegates,
];

final _english = lookupAppLocalizations(const Locale('en'));

/// The messages in the phone's own language, for text built where no [BuildContext] reaches (a service's failure,
/// an exception's message). A widget uses `context.l10n`. Picks the closest supported language like `MaterialApp`.
AppLocalizations phoneL10n() => lookupAppLocalizations(
  basicLocaleListResolution(
    PlatformDispatcher.instance.locales,
    AppLocalizations.supportedLocales,
  ),
);

/// "a", "a and b", "a, b and c" in [l]'s language.
String listAnd(AppLocalizations l, List<String> items) => items.length < 2
    ? items.join()
    : l.mobile_app_list_and(
        items.sublist(0, items.length - 1).join(', '),
        items.last,
      );

extension AtlasL10n on BuildContext {
  /// The app's messages for this context's language. A subtree outside the app's `MaterialApp` (a widget test
  /// or a preview that has no delegates) speaks English instead of throwing.
  AppLocalizations get l10n =>
      Localizations.of<AppLocalizations>(this, AppLocalizations) ?? _english;
}
