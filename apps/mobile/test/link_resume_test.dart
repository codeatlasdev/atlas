// Regression, alpha.32 on a phone: the foreground probe gave a busy computer 2 s and then closed a healthy
// link, so the app kept reconnecting.
//
// The clock is fake, the link is a simulation: a dial takes [_dial], the computer answers each call after
// [_Link.answersAfter] (never, when its socket died in the background). The last test prints the time from
// foreground to the first fresh reply for the three cases.
import 'dart:async';
import 'dart:convert';

import 'package:fake_async/fake_async.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/transport/transport.dart';

const _device = MacDevice(nodeId: 'node', name: 'Mac');

/// Discovery, relay and handshake.
const _dial = Duration(milliseconds: 1500);
const _rtt = Duration(milliseconds: 80);

class _Storage extends MacStorage {
  _Storage() : super(storage: null);
  @override
  Future<String?> loadSecretKey() async => 'ab';
}

class _Link implements Transport {
  /// Null: nothing comes back (the socket died while the app slept).
  Duration? answersAfter = _rtt;
  bool closed = false;
  final _lines = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _lines.stream;

  @override
  Future<void> sendLine(String line) async {
    if (closed) throw StateError('closed');
    final id = (jsonDecode(line) as Map)['id'];
    final after = answersAfter;
    if (after == null) return;
    Timer(after, () {
      if (!closed) {
        _lines.add('{"id":$id,"ok":true,"data":{"proto":$kAppProto}}');
      }
    });
  }

  @override
  Future<void> close() async {
    closed = true;
    await _lines.close();
  }
}

class _Phone {
  _Phone(FakeAsync time, {this.onDial}) : _time = time {
    _container = ProviderContainer(
      overrides: [
        transportFactoryProvider.overrideWithValue((_, _) async {
          await Future<void>.delayed(_dial);
          final link = _Link();
          onDial?.call(link, links.length);
          links.add(link);
          return link;
        }),
        macStorageProvider.overrideWithValue(_Storage()),
      ],
    );
    _container.listen(connectionNotifierProvider(_device), (_, _) {});
    time.elapse(_dial + const Duration(seconds: 1));
  }

  final FakeAsync _time;
  final void Function(_Link link, int nth)? onDial;
  final links = <_Link>[];
  late final ProviderContainer _container;

  Multiplexer? get mux =>
      _container.read(connectionNotifierProvider(_device)).value;

  void foreground() => _container
      .read(connectionNotifierProvider(_device).notifier)
      .onForegrounded();

  /// Asks for the agents every 100 ms, as a screen would, and says when the first answer lands.
  Duration freshAfter() {
    Duration? at;
    final start = _time.elapsed;
    final asked = <Multiplexer>{};
    while (at == null && _time.elapsed - start < const Duration(seconds: 60)) {
      final m = mux;
      if (m != null && asked.add(m)) {
        m.call('agent_status_all').then((r) {
          if (r['ok'] == true) at ??= _time.elapsed - start;
        });
      }
      _time.elapse(const Duration(milliseconds: 100));
    }
    return at!;
  }

  void dispose() => _container.dispose();
}

void main() {
  test('a computer that is slow to answer keeps its link', () {
    fakeAsync((time) {
      final phone = _Phone(
        time,
        onDial: (link, nth) {
          if (nth > 0) link.answersAfter = const Duration(seconds: 6);
        },
      );
      final first = phone.mux;
      // Busy: everything it sends takes 6 s, on this link and on any other.
      phone.links.single.answersAfter = const Duration(seconds: 6);
      phone.foreground();
      time.elapse(const Duration(seconds: 15));
      expect(identical(phone.mux, first), isTrue);
      expect(phone.links.first.closed, isFalse);
      // Whatever was dialled meanwhile is gone.
      expect(phone.links.skip(1).every((l) => l.closed), isTrue);
      phone.dispose();
    });
  });

  test('a link that died in the background is replaced, and the screen never loses its connection object', () {
    fakeAsync((time) {
      final phone = _Phone(time);
      final first = phone.mux;
      phone.links.single.answersAfter = null;
      phone.foreground();
      for (var i = 0; i < 100; i++) {
        time.elapse(const Duration(milliseconds: 100));
        expect(phone.mux, isNotNull, reason: 'after ${i * 100} ms');
      }
      expect(identical(phone.mux, first), isFalse);
      expect(phone.links.first.closed, isTrue);
      phone.dispose();
    });
  });

  test('time from foreground to a fresh reply', () {
    final over = <String>[];
    for (final (name, answers, limit) in <(String, Duration?, Duration)>[
      ('idle computer, link alive', _rtt, const Duration(milliseconds: 200)),
      (
        'busy computer (6 s), link alive',
        const Duration(seconds: 6),
        const Duration(seconds: 7),
      ),
      ('link died in the background', null, const Duration(milliseconds: 5000)),
    ]) {
      fakeAsync((time) {
        // Every link of a busy computer is as slow as the first one.
        final phone = _Phone(
          time,
          onDial: (link, nth) {
            if (nth > 0 && answers != null) link.answersAfter = answers;
          },
        );
        phone.links.single.answersAfter = answers;
        phone.foreground();
        final took = phone.freshAfter();
        // ignore: avoid_print
        print('foreground -> fresh, $name: ${took.inMilliseconds} ms');
        if (took > limit) over.add('$name: ${took.inMilliseconds} ms');
        phone.dispose();
      });
    }
    expect(over, isEmpty);
  });
}
