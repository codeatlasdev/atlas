// How long the phone takes to notice a hostd that died, was updated or went out of reach, and to be live again: the real
// `atlas hostd` binary, the app's own [ConnectionNotifier] and [Multiplexer], and the native iroh library. Run through
// `crates/atlas-cli/tests/hostd/phone_rig.rs`, which gives it the binary and a fake home; skipped anywhere else.
//
// Loopback, no relay, and the phone only ever has the addresses of the pairing. "Network gone" and "slow" hold the lines at the transport (QUIC delivers
// late, never loses), not the datagrams.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/transport/frb_transport.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/src/rust/frb_generated.dart';

const _key = '0707070707070707070707070707070707070707070707070707070707070707';

class _Storage extends MacStorage {
  @override
  Future<String?> loadSecretKey() async => _key;
}

/// The network between the phone and the computer.
class _Net {
  bool down = false;
  Duration delay = Duration.zero;
  Completer<void>? _up;

  void cut(bool value) {
    down = value;
    if (value) {
      _up = Completer<void>();
    } else {
      _up?.complete();
    }
  }

  Future<void> cross() async {
    if (delay > Duration.zero) await Future<void>.delayed(delay);
    while (down) {
      await _up!.future;
    }
  }
}

class _Wire implements Transport {
  _Wire(this.inner, this.net) {
    var tail = Future<void>.value();
    final held = net.cross;
    inner.incomingLines.listen(
      (line) {
        final crossing = held();
        tail = tail.then((_) => crossing).then((_) {
          if (!_out.isClosed) _out.add(line);
        });
      },
      onDone: () => tail = tail.then((_) => _out.close()),
      onError: (Object e) => _out.isClosed ? null : _out.addError(e),
    );
  }

  final Transport inner;
  final _Net net;
  final _out = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _out.stream;

  @override
  Future<void> sendLine(String line) async {
    unawaited(net.cross().then((_) => inner.sendLine(line)).catchError((_) {}));
  }

  @override
  Future<void> close() async {
    await inner.close();
    if (!_out.isClosed) await _out.close();
  }
}

void main() {
  final bin = Platform.environment['ATLAS_RIG_BIN'];

  test(
    'the phone against a real hostd',
    () async {
      await RustLib.init(
        externalLibrary: ExternalLibrary.open(
          '${Directory.current.path}/native/target/debug/libatlas_mobile_native.dylib',
        ),
      );
      final dir = '${Platform.environment['ATLAS_RIG_DIR']}/hostd';
      const env = {'ATLAS_MOBILE_RELAY': '0', 'ATLAS_MOBILE_LOOPBACK': '1'};

      Future<Process> start() =>
          Process.start(bin!, ['hostd', '--dir', dir], environment: env)
            ..then((p) {
              p.stdout.drain<void>();
              p.stderr.drain<void>();
            });

      /// What `atlas crew pair` prints: a code, the node id and the addresses, once hostd answers.
      Future<Map<String, dynamic>> invite() async {
        for (var i = 0; i < 200; i++) {
          final r = await Process.run(bin!, [
            'hostd',
            '--mobile-pair',
            '--dir',
            dir,
          ], environment: env);
          if (r.exitCode == 0) {
            return jsonDecode(r.stdout as String) as Map<String, dynamic>;
          }
          await Future<void>.delayed(const Duration(milliseconds: 50));
        }
        throw StateError('hostd never answered');
      }

      var daemon = await start();
      final first = await invite();
      final addrs = (first['addrs'] as List).cast<String>();
      final node = first['node_id'] as String;
      final device = MacDevice(nodeId: node, name: 'rig', addrs: addrs);

      final pairing = Multiplexer(
        await FrbTransport.connect(
          secretKeyHex: _key,
          nodeId: node,
          addrs: addrs,
        ),
      );
      final paired = await pairing.call('pair', {
        'code': first['code'],
        'name': 'rig',
      });
      expect(paired['ok'], true, reason: '$paired');
      await pairing.close();

      final net = _Net();
      final clock = Stopwatch()..start();
      var dials = <Duration>[];
      final container = ProviderContainer(
        overrides: [
          macStorageProvider.overrideWithValue(_Storage()),
          transportFactoryProvider.overrideWithValue((_, key) async {
            dials.add(clock.elapsed);
            await net.cross();
            return _Wire(
              await FrbTransport.connect(
                secretKeyHex: key,
                nodeId: node,
                addrs: addrs,
              ),
              net,
            );
          }),
        ],
      );
      Duration? said;
      container.listen(linkStalledProvider(device), (_, stalled) {
        if (stalled) said ??= clock.elapsed;
      });
      String told(Duration from) => said == null
          ? 'nothing said'
          : 'said after ${((said! - from).inMilliseconds / 1000).toStringAsFixed(2)} s';
      final hold = container.listen(
        connectionNotifierProvider(device),
        (_, _) {},
      );
      Multiplexer? mux() => hold.read().value;

      /// Whether the link the app holds answers within half a second.
      Future<bool> live() async {
        final m = mux();
        if (m == null || m.isClosed) return false;
        final r = await m
            .call('info')
            .timeout(const Duration(milliseconds: 500), onTimeout: () => {});
        return r['ok'] == true && identical(m, mux());
      }

      Future<Duration> until(
        Future<bool> Function() ok, [
        Duration limit = const Duration(seconds: 90),
      ]) async {
        final from = clock.elapsed;
        while (!await ok()) {
          if (clock.elapsed - from > limit) return limit;
          await Future<void>.delayed(const Duration(milliseconds: 20));
        }
        return clock.elapsed - from;
      }

      String s(Duration d) =>
          '${(d.inMilliseconds / 1000).toStringAsFixed(2)} s';

      /// From [fault]: the first dial after it (noticed) and the first answered request on another link (live).
      Future<void> measure(String name, Future<void> Function() fault) async {
        await until(live);
        final before = mux();
        dials = [];
        final at = clock.elapsed;
        said = null;
        await fault();
        final back = await until(
          () async => !identical(mux(), before) && await live(),
        );
        final noticed = dials.isEmpty ? 'no dial' : s(dials.first - at);
        stdout.writeln(
          'RIG $name: noticed $noticed, live again ${s(clock.elapsed - at)}, ${dials.length} dial(s), ${told(at)}',
        );
        expect(back, lessThan(const Duration(seconds: 90)), reason: name);
      }

      await measure('hostd killed and started', () async {
        daemon.kill(ProcessSignal.sigkill);
        await daemon.exitCode;
        daemon = await start();
      });

      await measure('hostd updated', () async {
        final r = await Process.run(bin!, [
          'hostd',
          '--upgrade',
          '--dir',
          dir,
        ], environment: env);
        expect(r.exitCode, 0, reason: '${r.stdout}${r.stderr}');
      });

      for (final (name, set) in [
        (
          'network gone 5 s',
          () async {
            net.cut(true);
            await Future<void>.delayed(const Duration(seconds: 5));
            net.cut(false);
          },
        ),
        (
          'network slow (2 s each way, 15 s)',
          () async {
            net.delay = const Duration(seconds: 2);
            await Future<void>.delayed(const Duration(seconds: 15));
            net.delay = Duration.zero;
          },
        ),
      ]) {
        await until(live);
        final before = mux();
        dials = [];
        final at = clock.elapsed;
        said = null;
        await set();
        final restored = clock.elapsed;
        await until(live);
        stdout.writeln(
          'RIG $name: first dial ${dials.isEmpty ? 'none' : s(dials.first - at)}, ${dials.length} dial(s), '
          'live ${s(clock.elapsed - restored)} after the network was back, '
          'link ${identical(mux(), before) ? 'kept' : 'replaced'}, ${told(at)}',
        );
      }

      hold.close();
      container.dispose();
      daemon.kill();
      await daemon.exitCode;
    },
    skip: bin == null ? 'run through tests/hostd/phone_rig.rs' : false,
    timeout: const Timeout(Duration(minutes: 8)),
  );
}
