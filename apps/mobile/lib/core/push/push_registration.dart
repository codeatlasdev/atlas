import 'dart:async';

import 'package:flutter/foundation.dart';

import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/push/push_result.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';

/// Whether the `info` response data says the host takes `push_register`: a crew server (`crew`, its
/// crewmates push) or a hostd that pushes about its own agents (`push`, every hostd from this change
/// on). An older plain hostd has neither and would answer an unknown command.
///
/// Pure function; easy to unit-test independently.
bool hostCanPush(Map<String, dynamic>? data) {
  final caps = data?['caps'] as List?;
  return caps?.contains('crew') == true || caps?.contains('push') == true;
}

/// Calls `info` on [mux] and says whether the host takes `push_register` ([hostCanPush]); a
/// [PushFail] names the reason (too old, refused, no answer).
Future<PushResult<void>> checkCanPush(Multiplexer mux) async {
  try {
    final resp = await mux.call('info').timeout(const Duration(seconds: 5));
    if (resp['ok'] != true) {
      final why = explained(
        phoneL10n(),
        HostRefusal.fromReply(resp, computer: true),
        phoneL10n().mobile_push_registration_computer_refused_info,
      );
      return PushFail(why.message, why.details);
    }
    if (hostCanPush(resp['data'] as Map<String, dynamic>?)) {
      return const PushOk(null);
    }
    return PushFail(phoneL10n().mobile_push_registration_computer_too_old_send);
  } on TimeoutException {
    return PushFail(
      phoneL10n().mobile_push_registration_computer_did_not_answer,
    );
  } catch (e) {
    return PushFail(
      phoneL10n().mobile_push_registration_computer_could_not_asked(e),
    );
  }
}

/// Gets the relay's grant for an FCM [token]. Injectable: tests answer it without a network, the
/// app uses [fetchPushGrant].
typedef PushGrantFetcher = Future<PushResult<String>> Function(String token);

/// Registers [token] with the computer behind [mux]: asks the relay for the token's grant, then
/// `push_register {token, platform, grant}` (the crew server presents the grant on every notify;
/// without it the relay answers 403, issue #205). A [PushFail] says which step failed and why.
///
/// With no grant nothing is registered: the server would keep an entry the relay can never accept.
/// The next connect tries again.
Future<PushResult<void>> registerPush(
  Multiplexer mux,
  String token,
  PushGrantFetcher fetchGrant,
) async {
  try {
    final grant = await fetchGrant(token);
    if (grant is PushFail<String>) return PushFail(grant.reason, grant.details);
    final resp = await mux.call('push_register', {
      'token': token,
      'platform': 'fcm',
      'grant': (grant as PushOk<String>).value,
    });
    if (resp['ok'] == true) return const PushOk(null);
    final why = explained(
      phoneL10n(),
      HostRefusal.fromReply(resp, computer: true),
      phoneL10n().mobile_push_registration_computer_refused_registration,
    );
    return PushFail(why.message, why.details);
  } catch (e) {
    debugPrint('atlas-mobile: push_register failed: $e');
    return PushFail(
      phoneL10n().mobile_push_registration_registering_computer_failed(
        phoneL10n().mobile_problem_no_words,
      ),
      '$e',
    );
  }
}
