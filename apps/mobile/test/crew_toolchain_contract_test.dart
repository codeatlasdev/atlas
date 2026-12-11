// Contract: `crew_toolchain_status` as hostd really sends it (testdata/crew/crew_toolchain.json is written by hostd's
// serializer: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::toolchain, never by hand). The phone reads it and
// shows what each project's pin lacks; it installs nothing.
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_toolchain.dart';

final _fixture =
    jsonDecode(File('../../testdata/crew/crew_toolchain.json').readAsStringSync())
        as Map<String, dynamic>;

CrewToolchain _read(String key) =>
    CrewToolchain.fromJson((_fixture[key] as Map).cast<String, dynamic>());

void main() {
  test('a server with nothing installed says the whole channel is missing', () {
    final t = _read('none');
    expect(t.isolated, isTrue);
    expect(t.toolchains, isEmpty);
    final p = t.projects.single;
    expect(p.channel, '1.100.0');
    expect(p.met, isFalse);
    expect(p.missingChannel, isTrue);
  });

  test('a channel without its component and target names exactly those', () {
    final p = _read('partial').projects.single;
    expect(p.met, isFalse);
    expect(p.missingChannel, isFalse);
    expect(p.missingParts, ['clippy', 'aarch64-apple-darwin']);
    expect(_read('partial').toolchains, ['1.100.0-x86_64-unknown-linux-gnu']);
  });

  test('a met pin is met', () {
    final p = _read('met').projects.single;
    expect(p.met, isTrue);
    expect(p.missingParts, isEmpty);
  });

  test('a server without per-crewmate users has no shared home to show', () {
    expect(_read('not_isolated').isolated, isFalse);
    expect(CrewToolchain.fromJson(const {}).isolated, isFalse);
    expect(CrewToolchain.unavailable.isolated, isFalse);
  });
}
