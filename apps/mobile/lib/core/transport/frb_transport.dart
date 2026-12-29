import 'dart:async';

import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/src/rust/api.dart' as native;

import 'transport.dart';

/// [Transport] backed by the native iroh crate (`apps/mobile/native`).
final class FrbTransport implements Transport {
  FrbTransport._(this._conn) {
    _readLoop();
  }

  final native.NativeConn _conn;
  final _lines = StreamController<String>.broadcast();
  bool _open = true;

  /// So [close] is idempotent even when [_readLoop] sets [_open] to false on a remote close.
  bool _closed = false;

  /// The one iroh endpoint of the app, reused by every dial: discovery and the relay session start once,
  /// not on every reconnect. Keyed by the identity it was opened with.
  static (String, Future<native.NativeEndpoint>)? _shared;

  static Future<native.NativeEndpoint> _endpoint(String secretKeyHex) {
    final shared = _shared;
    if (shared != null && shared.$1 == secretKeyHex) return shared.$2;
    final opening = native.open(secretKeyHex: secretKeyHex);
    _shared = (secretKeyHex, opening);
    // A bind that failed is tried again by the next dial.
    opening.then<void>(
      (_) {},
      onError: (Object _) {
        if (identical(_shared?.$2, opening)) _shared = null;
      },
    );
    return opening;
  }

  /// Tells the endpoint the network may have changed while the app was away, so it rebinds its sockets
  /// now instead of on the first failed send. Nothing to tell before the first dial.
  static Future<void> networkChanged() async {
    final shared = _shared;
    if (shared == null) return;
    await native.networkChange(ep: await shared.$2);
  }

  @override
  Stream<String> get incomingLines => _lines.stream;

  /// Dial the Mac [nodeId] as the phone identity [secretKeyHex] (32 bytes, hex).
  /// [addrs] and [relay] are the optional hints from the pairing QR code.
  static Future<FrbTransport> connect({
    required String secretKeyHex,
    required String nodeId,
    required List<String> addrs,
    String? relay,
  }) async {
    final conn = await native.connect(
      ep: await _endpoint(secretKeyHex),
      nodeId: nodeId,
      addrs: addrs,
      relay: relay,
    );
    return FrbTransport._(conn);
  }

  Future<void> _readLoop() async {
    try {
      while (_open) {
        final line = await native.readLine(conn: _conn);
        if (line == null) break;
        _lines.add(line);
      }
    } catch (e) {
      if (_open) _lines.addError(e);
    }
    _open = false;
    await _lines.close();
  }

  @override
  Future<void> sendLine(String line) async {
    if (!_open) throw StateError(phoneL10n().mobile_app_connection_closed);
    await native.sendLine(conn: _conn, line: line);
  }

  @override
  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    _open = false;
    try {
      await native.closeConn(conn: _conn);
    } catch (_) {
      // Best-effort: the stream may already be gone after a remote close.
    }
  }
}
