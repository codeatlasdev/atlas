import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:atlas_mobile/core/push/push_result.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// The push relay the phone gets its grant from: the one crew servers notify through. Override
/// with `--dart-define=ATLAS_PUSH_RELAY=<url>` for a self-hosted relay (the crew servers need the
/// same value in their `ATLAS_PUSH_RELAY`).
const pushRelayUrl = String.fromEnvironment(
  'ATLAS_PUSH_RELAY',
  defaultValue: 'https://push.codeatlas.com.br',
);

/// Asks the relay for the grant of an FCM [token] (`POST /v1/register`). A grant proves nothing
/// about the phone; it is what crew servers must present to have the relay notify this token
/// (issue #205). A [PushFail] says why (offline, rate limited, relay down or too old): the caller
/// shows it and retries on its next connect.
Future<PushResult<String>> fetchPushGrant(
  String token, {
  String relay = pushRelayUrl,
  Duration timeout = const Duration(seconds: 10),
}) async {
  final http = HttpClient()..connectionTimeout = timeout;
  try {
    final req = await http
        .postUrl(
          Uri.parse('${relay.replaceFirst(RegExp(r'/+$'), '')}/v1/register'),
        )
        .timeout(timeout);
    req.headers.contentType = ContentType.json;
    req.write(jsonEncode({'token': token}));
    final resp = await req.close().timeout(timeout);
    final body = await resp.transform(utf8.decoder).join().timeout(timeout);
    final status = resp.statusCode;
    if (status != 200) return PushFail(_relayRefusal(status));
    try {
      final grant = (jsonDecode(body) as Map<String, dynamic>)['grant'];
      if (grant is String && grant.isNotEmpty) return PushOk(grant);
    } catch (_) {
      // Falls through to the same answer as a body without a grant.
    }
    return PushFail(phoneL10n().mobile_push_relay_push_relay_sent_unexpected);
  } on TimeoutException {
    return PushFail(phoneL10n().mobile_push_relay_push_relay_did_not);
  } on SocketException {
    return PushFail(phoneL10n().mobile_push_relay_push_relay_could_not);
  } catch (e) {
    return PushFail(
      phoneL10n().mobile_push_relay_push_relay_could_not_2(
        phoneL10n().mobile_problem_no_words,
      ),
      '$e',
    );
  } finally {
    http.close(force: true);
  }
}

String _relayRefusal(int status) => switch (status) {
  429 => phoneL10n().mobile_push_relay_push_relay_says_too,
  400 ||
  401 ||
  403 => phoneL10n().mobile_push_relay_push_relay_refused_phone(status),
  >= 500 => phoneL10n().mobile_push_relay_push_relay_down_http(status),
  _ => phoneL10n().mobile_push_relay_push_relay_answered_http(status),
};
