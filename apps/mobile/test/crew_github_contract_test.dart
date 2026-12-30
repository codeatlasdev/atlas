import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_github.dart';

void main() {
  // The three answers a real hostd wrote (Rust: the_github_status_over_the_wire_and_its_fixture).
  final fixture = jsonDecode(
    File('../../testdata/crew/crew_github_status.json').readAsStringSync(),
  ) as Map<String, dynamic>;
  CrewGithubStatus status(String name) =>
      CrewGithubStatus.fromJson(fixture[name] as Map<String, dynamic>);

  test('CrewGithubStatus parses a logged in server', () {
    expect(status('logged_in').installed, isTrue);
    expect(status('logged_in').login, equals('alice'));
  });

  test('CrewGithubStatus handles a null login and a server without gh', () {
    expect(status('logged_out').installed, isTrue);
    expect(status('logged_out').login, isNull);
    expect(status('not_installed').installed, isFalse);
    expect(status('not_installed').login, isNull);
  });

  test('a server connected through its app alone is connected as the bot', () {
    expect(status('app_connected').login, equals('atlas-crew-box[bot]'));
    expect(status('app_connected').viaApp, isTrue);
    expect(status('logged_in').viaApp, isFalse);
  });

  test('CrewGithubLogin parses crew_github_login_start response', () {
    final flow = CrewGithubLogin.fromJson({
      'user_code': 'ABCD-1234',
      'verification_uri': 'https://github.com/login/device',
    });
    expect(flow.userCode, equals('ABCD-1234'));
    expect(flow.verificationUri, equals('https://github.com/login/device'));
  });
}
