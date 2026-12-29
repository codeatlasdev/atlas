import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/legacy.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart' show runEventsCap;
import 'package:atlas_mobile/core/protocol/crew_sync.dart' show syncCap;
import 'package:atlas_mobile/core/protocol/crew_text.dart' show streamCap;
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/transport/crew_transport.dart';
import 'package:atlas_mobile/core/transport/frb_transport.dart';
import 'package:atlas_mobile/core/transport/transport.dart';

/// Factory that creates a [Transport] for a given [MacDevice].
typedef TransportFactory = Future<Transport> Function(
  MacDevice device,
  String secretKeyHex,
);

/// The demo computer is answered in the app; every other one is dialled.
Future<Transport> _defaultTransportFactory(
  MacDevice device,
  String secretKeyHex,
) async => isDemo(device)
    ? demoTransport()
    : await FrbTransport.connect(
        secretKeyHex: secretKeyHex,
        nodeId: device.nodeId,
        addrs: device.addrs,
        relay: device.relay,
      );

/// [dial] that gives the connection the computer's LAN address hints only once the person was told why the
/// phone is about to talk to their local network (iOS shows the Local Network prompt on the first such
/// packet). Before that the connection goes through the relay, which always works.
@visibleForTesting
TransportFactory withLocalNetworkGate(
  PermissionsPort permissions,
  TransportFactory dial,
) => (device, secretKeyHex) async {
  final lan =
      await permissions.status(AtlasPermission.localNetwork) !=
      PermissionState.notAsked;
  return dial(lan ? device : device.withoutLanHints(), secretKeyHex);
};

final transportFactoryProvider = Provider<TransportFactory>(
  (ref) => withLocalNetworkGate(
    ref.read(permissionsProvider),
    _defaultTransportFactory,
  ),
);

/// Provides the [MacStorage] singleton.
final macStorageProvider = Provider<MacStorage>((ref) => MacStorage());

/// Paired computers from secure storage. The one copy: pairing and forgetting
/// invalidate it, and every tab reads it.
final pairedDevicesProvider = FutureProvider.autoDispose<List<MacDevice>>(
  (ref) => ref.read(macStorageProvider).loadDevices(),
);

/// Showing the in-app demo computer instead of the paired ones. Not saved: a relaunch
/// leaves the demo.
final demoModeProvider = StateProvider<bool>((ref) => false);

/// Why a computer is not connected although it answered: its hostd and this app disagree on the
/// protocol (#302). Null when they agree or nothing has been checked. Set by [ConnectionNotifier] on
/// every connect, which never retries on its own for this: only a foreground, a pull to refresh
/// or "Try again" checks again.
final protocolMismatchProvider =
    StateProvider.family<ProtocolMismatch?, MacDevice>((ref, device) => null);

/// Until when a computer that said it is being updated (`info.upgrading` on connect, the `hostd_upgrading` push) is
/// waited for; `null` when it never said so.
final upgradeUntilProvider = StateProvider.family<DateTime?, MacDevice>(
  (ref, device) => null,
);

/// Manages the [Multiplexer] lifecycle for a single paired Mac.
///
/// - Reconnects with exponential backoff (1 s → 30 s) while the app is foregrounded.
/// - Disconnects 30 s after the app backgrounds.
/// - On foreground a silent connection is raced against a new one instead of being thrown away.
/// - Family key: [MacDevice] (equality on nodeId keeps the provider stable).
final connectionNotifierProvider = AsyncNotifierProvider.autoDispose
    .family<ConnectionNotifier, Multiplexer?, MacDevice>(
      ConnectionNotifier.new,
    );

class ConnectionNotifier extends AsyncNotifier<Multiplexer?> {
  ConnectionNotifier(this._device);
  final MacDevice _device;
  static const Duration _backgroundGrace = Duration(seconds: 30);
  static const int _maxBackoff = 30;

  Multiplexer? _mux;

  /// How long the connect check waits for `info` before letting the link through unchecked.
  @visibleForTesting
  Duration probeTimeout = const Duration(seconds: 2);

  /// Silence after which a second connection is dialled beside the one in doubt. Dialling is cheap (the
  /// app keeps its endpoint) and hostd takes both; whichever answers first is kept.
  @visibleForTesting
  Duration hedgeAfter = const Duration(seconds: 1);

  /// Silence a busy computer cannot explain: only then, or when the connection itself closed, is a link
  /// declared dead. A slow answer is not a dead link.
  static const Duration _silence = Duration(seconds: 20);

  bool _proving = false;

  Timer? _reconnectTimer;
  Timer? _backgroundTimer;
  int _backoffSeconds = 1;
  bool _foregrounded = true;

  @override
  FutureOr<Multiplexer?> build() {
    ref.onDispose(_cleanup);
    final ready = _ready;
    if (ready != null) {
      _ready = null;
      _adopt(ready);
      return ready;
    }
    return _connect();
  }

  Future<Multiplexer?> _connect() async {
    // A crew server rides its Mac's connection: rebuilt whenever that one is.
    final via = _device.via;
    final parent = via == null
        ? null
        : ref.watch(connectionNotifierProvider(via).future);
    try {
      final Transport transport;
      if (parent != null) {
        final mac = await parent;
        if (mac == null || mac.isClosed) {
          // Its Mac answered but is too old or too new: the crew server shows that, not "offline".
          await _setMismatch(ref.read(protocolMismatchProvider(via!)));
          return null;
        }
        transport = CrewTransport(mac, _device.crewServer!);
      } else {
        transport = await _dial();
      }
      final mux = Multiplexer(transport);
      final mismatch = await _checkProto(mux);
      if (mismatch != null) {
        // The computer is up and answering: a reconnect loop would only repeat this. The next
        // foreground, pull to refresh or "Try again" checks it again.
        mux.close().ignore();
        await _setMismatch(mismatch);
        return null;
      }
      await _setMismatch(null);
      _adopt(mux);
      return mux;
    } catch (e) {
      debugPrint('atlas-mobile: connect to ${_device.nodeId} failed: $e');
      _scheduleReconnect();
      return null;
    }
  }

  Future<Transport> _dial() async {
    final secretKey = await ref.read(macStorageProvider).loadSecretKey() ?? '';
    return ref.read(transportFactoryProvider)(_device, secretKey);
  }

  void _adopt(Multiplexer mux) {
    _mux = mux;
    _backoffSeconds = 1;
    mux.pushEvents.listen((e) {
      if (e['ev'] == 'hostd_upgrading') _upgrading(e['wait_s']);
    });
    // Reconnect when transport closes (only while foregrounded).
    mux.done.then((_) {
      if (identical(mux, _mux) && _foregrounded && ref.mounted) {
        _scheduleReconnect();
      }
    });
  }

  /// Asks `info` once and compares its `proto`. No reply within [probeTimeout] or one that is not
  /// `ok` (a refused key, a link that died) says nothing about the protocol: it is let through, and
  /// the existing reconnect and foreground probe deal with a dead link as before.
  Future<ProtocolMismatch?> _checkProto(Multiplexer mux) async {
    final info = mux.call('info');
    // The capabilities are read even when the reply is late: a busy computer keeps what it can do.
    unawaited(
      info.then((r) {
        final data = r['ok'] == true ? r['data'] : null;
        final caps = data is Map ? data['caps'] : null;
        if (caps is List) mux.caps = caps.whereType<String>().toSet();
      }),
    );
    final resp = await info.timeout(probeTimeout, onTimeout: () => const {});
    if (resp['ok'] != true) return null;
    final data = resp['data'] as Map<String, dynamic>?;
    // Connected in the middle of an update: the push went by before.
    final upgrading = data?['upgrading'];
    if (upgrading is Map) _upgrading(upgrading['wait_s']);
    final mismatch = checkHostProto(data, _device);
    // A computer that can choose its pushes is asked for the run events and the attention list (#696), the reply as it is
    // written and the numbered pushes with their cursor (#709): an older one
    // never sends them, and a client that does not ask is pushed what it always was.
    if (mismatch == null &&
        ((data?['caps'] as List?) ?? const []).contains('push_wants')) {
      unawaited(
        mux
            .call('push_wants', {
              'caps': [runEventsCap, streamCap, syncCap],
            })
            .then<void>((_) {}, onError: (Object _) {}),
      );
    }
    return mismatch;
  }

  void _upgrading(Object? waitS) {
    if (waitS is! int || waitS <= 0) return;
    final until = DateTime.now().add(Duration(seconds: waitS));
    Future.microtask(() {
      if (ref.mounted) {
        ref.read(upgradeUntilProvider(_device).notifier).state = until;
      }
    });
  }

  /// Not inside `build`: Riverpod forbids changing another provider while one is building.
  Future<void> _setMismatch(ProtocolMismatch? m) => Future.microtask(() {
    if (ref.mounted) {
      ref.read(protocolMismatchProvider(_device).notifier).state = m;
    }
  });

  void _scheduleReconnect() {
    // Never reconnect while backgrounded: the background timer handles that path.
    if (!_foregrounded) return;
    _reconnectTimer?.cancel();
    final delay = Duration(seconds: _backoffSeconds);
    _backoffSeconds = (_backoffSeconds * 2).clamp(1, _maxBackoff);
    _reconnectTimer = Timer(delay, () {
      if (ref.mounted) {
        state = const AsyncValue.loading();
        ref.invalidateSelf();
      }
    });
  }

  /// Call when the app comes to the foreground. A connection can die silently while the app sits in
  /// the background (the phone suspends the socket, the network changes), so it is asked; a computer that
  /// takes long to answer keeps its link (see [_prove]). The screens keep the connection they have
  /// until a better one is there.
  Future<void> onForegrounded() async {
    _foregrounded = true;
    _backgroundTimer?.cancel();
    _backgroundTimer = null;
    unawaited(FrbTransport.networkChanged().catchError((Object _) {}));
    final mux = _mux;
    if (mux == null) {
      if (!state.isLoading) _reconnectNow();
      return;
    }
    // A crew server's link lives and dies with its Mac's, which proves itself.
    if (_device.via != null || _proving) return;
    _proving = true;
    try {
      await _prove(mux);
    } finally {
      _proving = false;
    }
  }

  Future<void> _prove(Multiplexer mux) async {
    final alive = mux.heard;
    unawaited(mux.call('info'));
    // `timeout` and not a delayed future: its timer goes with the answer.
    final quick = await Future.any([
      alive.then((_) => true),
      mux.done.then((_) => false),
    ]).timeout(hedgeAfter, onTimeout: () => false);
    if (quick || !ref.mounted || !identical(mux, _mux)) return;

    final spare = _spare();
    final never = Completer<Multiplexer?>().future;
    final winner = await Future.any<Multiplexer?>([
      alive.then((_) => mux),
      spare.then((s) => s ?? never),
    ]).timeout(_silence, onTimeout: () => null);
    // Whatever was dialled and not chosen is closed, also when it arrives later.
    unawaited(
      spare.then((s) {
        if (s != null && !identical(s, winner)) s.close().ignore();
      }),
    );
    if (identical(winner, mux)) return;
    if (!ref.mounted || !identical(mux, _mux) || !_foregrounded) {
      winner?.close().ignore();
      return;
    }
    if (winner == null) {
      _mux = null;
      mux.close().ignore();
      _reconnectNow();
      return;
    }
    // Built again around the new link, so whoever waits on `.future` gets it like after any reconnect;
    // the old one is closed by the dispose of this build.
    _ready = winner;
    ref.invalidateSelf();
  }

  /// A connection that already answered, for the next build.
  Multiplexer? _ready;

  /// A second connection that already answered, or null when none could be made.
  Future<Multiplexer?> _spare() async {
    try {
      final mux = Multiplexer(await _dial());
      final answered = mux.heard;
      final mismatch = await _checkProto(mux);
      if (mismatch == null) {
        await Future.any([answered, mux.done]);
        if (!mux.isClosed) return mux;
      }
      mux.close().ignore();
    } catch (e) {
      debugPrint('atlas-mobile: second dial to ${_device.nodeId} failed: $e');
    }
    return null;
  }

  void _reconnectNow() {
    _reconnectTimer?.cancel();
    _backoffSeconds = 1;
    state = const AsyncValue.loading();
    ref.invalidateSelf();
  }

  void onBackgrounded() {
    _foregrounded = false;
    // Cancel any pending reconnect so a backoff timer that fires while
    // backgrounded cannot open a new connection (battery + hostd routing).
    _reconnectTimer?.cancel();
    _backgroundTimer?.cancel();
    // The computer stops counting this phone as watching (it sends a notification instead). The state
    // keeps the closed connection: the screens keep what they show until the next one is there.
    _backgroundTimer = Timer(_backgroundGrace, () {
      _mux?.close();
      _mux = null;
    });
  }

  void _cleanup() {
    _reconnectTimer?.cancel();
    // Do NOT cancel _backgroundTimer here: _cleanup runs on every invalidateSelf
    // rebuild. Cancelling it would leave an in-background mux open forever.
    // The timer fires harmlessly after _mux is set to null by _cleanup.
    _mux?.close();
    _mux = null;
  }
}
