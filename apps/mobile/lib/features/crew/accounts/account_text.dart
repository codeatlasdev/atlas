/// The words of engine accounts (#1266): a name, a state and a refusal, in the app's language, from what hostd's
/// `crew_engine_status` says (never from its English text).
library;

import 'package:intl/intl.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

/// "Work Claude", or "Default sign-in" for the sign-in the crew user had.
String accountName(AppLocalizations l, EngineAccount a) =>
    a.isDefault || a.label.isEmpty ? l.mobile_crew_accounts_default : a.label;

/// The label of an account in a task record (`run.account.label`): empty is the default sign-in.
String accountLabelName(AppLocalizations l, String label) =>
    label.isEmpty ? l.mobile_crew_accounts_default : label;

/// A time of day, from unix [seconds].
String accountTime(String locale, int seconds) =>
    DateFormat.jm(locale)
        .format(DateTime.fromMillisecondsSinceEpoch(seconds * 1000));

/// What a row says under an account's name: the hold (with its end time) wins over "Signed in".
String accountStateText(
  AppLocalizations l,
  String locale,
  EngineAccount a,
  int nowSeconds,
) {
  if (a.atLimit(nowSeconds)) {
    final time = accountTime(locale, a.holdUntil!);
    return a.holdKnown
        ? l.mobile_crew_accounts_hold_until(time)
        : l.mobile_crew_accounts_hold_about(time);
  }
  return switch (a.state) {
    'signed_in' => l.mobile_crew_accounts_state_ready,
    'needs_signin' =>
      a.isApiKey
          ? l.mobile_crew_accounts_state_key_gone
          : l.mobile_crew_accounts_state_needs_signin,
    'not_installed' => l.mobile_crew_accounts_state_not_installed,
    _ => l.mobile_crew_accounts_state_unknown,
  };
}

/// Why an account was not added or saved: hostd's coded refusal in the app's language, else its own text.
String accountRefusalText(AppLocalizations l, Object error) {
  if (error is HostRefusal) {
    final engine =
        engineLabels[error.args['engine']] ??
        (error.args['engine'] as String? ?? '');
    switch (error.code) {
      case 'crew.engine_account.key_refused':
        switch (error.args['reason']) {
          case 'rejected':
            return l.mobile_crew_accounts_key_rejected(
              engine,
              '${error.args['status'] ?? ''}',
            );
          case 'unreachable':
            return l.mobile_crew_accounts_key_unreachable;
          case 'empty':
            return l.mobile_crew_accounts_key_empty;
          case 'long':
            return l.mobile_crew_accounts_key_long;
        }
      case 'crew.engine_account.unsupported':
        switch (error.args['reason']) {
          case 'engine':
            return l.mobile_crew_accounts_unsupported_engine(engine);
          case 'isolated_codex':
            return l.mobile_crew_accounts_unsupported_isolated_codex;
        }
    }
  }
  return problemLine(l, error);
}
