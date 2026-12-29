// A hostd that dies says nothing: the phone only learnt it when QUIC gave the connection up, half a minute later. In
// front, a quiet link is asked, and a silent one gets a second connection beside it (tester.pump is the clock).
import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/transport/transport.dart';

class _Storage extends MacStorage {
  @override
  Future<String?> loadSecretKey() async => null;
}

/// A computer at the end of a link: it answers every request after [delay], or never.
class _Link implements Transport {
  _Link({this.answers = true, this.delay = Duration.zero});
  bool answers;
  Duration delay;
  bool closed = false;
  final sent = <String>[];
  final _lines = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _lines.stream;

  @override
  Future<void> sendLine(String line) async {
    final request = jsonDecode(line) as Map<String, dynamic>;
    sent.add(request['cmd'] as String);
    if (!answers) return;
    Timer(delay, () {
      if (!closed) {
        _lines.add(
          '{"id":${request['id']},"ok":true,"data":{"proto":$kAppProto}}',
        );
      }
    });
  }

  @override
  Future<void> close() async {
    if (closed) return;
    closed = true;
    await _lines.close();
  }
}

const _step = Duration(milliseconds: 100);
final _device = MacDevice(nodeId: 'node', name: 'Mac');

class _Phone {
  _Phone(this.tester, _Link Function(int dial) dial) {
    container = ProviderContainer(
      overrides: [
        macStorageProvider.overrideWithValue(_Storage()),
        transportFactoryProvider.overrideWithValue((_, _) async {
          final link = dial(links.length);
          links.add(link);
          return link;
        }),
      ],
    );
    container.listen(connectionNotifierProvider(_device), (_, _) {});
    container.listen(linkStalledProvider(_device), (_, stalled) {
      if (stalled) said.add(elapsed);
    });
  }

  final WidgetTester tester;
  late final ProviderContainer container;
  final links = <_Link>[];
  final said = <Duration>[];
  Duration elapsed = Duration.zero;

  Multiplexer? get mux =>
      container.read(connectionNotifierProvider(_device)).value;
  ConnectionNotifier get notifier =>
      container.read(connectionNotifierProvider(_device).notifier);
  bool get stalled => container.read(linkStalledProvider(_device));

  Future<void> pass(Duration time) async {
    for (var t = Duration.zero; t < time; t += _step) {
      elapsed += _step;
      await tester.pump(_step);
    }
  }

  Future<void> end() async {
    container.dispose();
    await tester.pump(const Duration(seconds: 30));
  }
}

void main() {
  testWidgets('a computer that went silent is left within two seconds', (
    tester,
  ) async {
    final phone = _Phone(tester, (_) => _Link());
    await phone.pass(const Duration(seconds: 5));
    final first = phone.mux;
    expect(phone.links, hasLength(1), reason: 'an answering link is kept');
    expect(phone.links[0].sent, contains('ping'));

    phone.links[0].answers = false;
    await phone.pass(const Duration(milliseconds: 2500));
    expect(phone.links, hasLength(2));
    expect(phone.mux, isNot(same(first)));
    expect(phone.links[0].closed, isTrue);
    expect(phone.said, isEmpty, reason: 'back in time: nothing to say');
    await phone.end();
  });

  testWidgets('a computer that stays away is said to be, and dialled less', (
    tester,
  ) async {
    var dead = false;
    final phone = _Phone(tester, (_) => _Link(answers: !dead));
    await phone.pass(const Duration(seconds: 3));
    dead = true;
    phone.links[0].answers = false;
    final from = phone.elapsed;
    await phone.pass(const Duration(milliseconds: 900));
    expect(phone.stalled, isFalse, reason: 'not yet two seconds of silence');
    await phone.pass(const Duration(milliseconds: 2100));
    expect(phone.stalled, isTrue);
    expect(phone.said.single - from, lessThan(const Duration(seconds: 3)));
    await phone.pass(const Duration(seconds: 56));
    // A dial per beat would be over a hundred.
    expect(phone.links.length, lessThan(20), reason: 'backs off');

    dead = false;
    await phone.pass(const Duration(seconds: 40));
    expect(phone.stalled, isFalse);
    expect(phone.mux?.isClosed, isFalse);
    await phone.end();
  });

  testWidgets('a slow computer keeps its link and is not dialled in a loop', (
    tester,
  ) async {
    var delay = Duration.zero;
    final phone = _Phone(tester, (_) => _Link(delay: delay));
    await phone.pass(const Duration(seconds: 2));
    final first = phone.mux;
    // Every answer takes two seconds, on the new connections too.
    delay = const Duration(seconds: 2);
    phone.links[0].delay = delay;
    await phone.pass(const Duration(seconds: 60));
    expect(phone.mux, same(first));
    expect(phone.links[0].closed, isFalse);
    expect(phone.links.length, lessThanOrEqualTo(8));
    await phone.end();
  });

  testWidgets('nothing runs while the app is in the background', (
    tester,
  ) async {
    final phone = _Phone(tester, (_) => _Link());
    await phone.pass(const Duration(seconds: 2));
    phone.notifier.onBackgrounded();
    final sent = phone.links[0].sent.length;
    phone.links[0].answers = false;
    await phone.pass(const Duration(seconds: 25));
    expect(phone.links[0].sent, hasLength(sent));
    expect(phone.links, hasLength(1));
    expect(phone.stalled, isFalse);
    await phone.end();
  });

  testWidgets('a connection that closed is only said after two seconds', (
    tester,
  ) async {
    var up = true;
    final phone = _Phone(tester, (_) {
      if (!up) throw StateError('unreachable');
      return _Link();
    });
    await phone.pass(const Duration(seconds: 2));
    up = false;
    await phone.links[0].close();
    await phone.pass(const Duration(milliseconds: 1800));
    expect(phone.stalled, isFalse);
    await phone.pass(const Duration(milliseconds: 500));
    expect(phone.stalled, isTrue);
    up = true;
    await phone.pass(const Duration(seconds: 10));
    expect(phone.stalled, isFalse);
    await phone.end();
  });
}
