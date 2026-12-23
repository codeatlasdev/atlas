/// A crew server that is being updated (#1245): hostd says so (`hostd_upgrading`) before it goes down.
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// How often a server that is being updated is asked whether it is back.
const _poll = Duration(seconds: 2);

/// Whether `device` announced an update and has neither come back nor used up its window. What it says then
/// is "Updating", not "Can't reach".
final crewUpdatingProvider =
    NotifierProvider.family<CrewUpdating, bool, MacDevice>(CrewUpdating.new);

class CrewUpdating extends Notifier<bool> {
  CrewUpdating(this.device);
  final MacDevice device;
  Timer? _window;
  Timer? _ask;
  final _waiting = <Completer<void>>[];

  @override
  bool build() {
    ref.listen(devicePushEventsProvider(device), (_, ev) {
      final e = ev.value;
      if (e?['ev'] == 'hostd_upgrading') _announced(e!['wait_s'] as int? ?? 0);
    });
    ref.onDispose(() {
      _window?.cancel();
      _ask?.cancel();
    });
    return false;
  }

  /// Completes when the server is not being updated: at once, or when it is back or out of its window.
  Future<void> whenBack() {
    if (!state) return Future.value();
    final c = Completer<void>();
    _waiting.add(c);
    return c.future;
  }

  void _announced(int waitS) {
    if (waitS <= 0 || state) return;
    state = true;
    _window = Timer(Duration(seconds: waitS), _over);
    _ask = Timer.periodic(_poll, (_) async {
      final mux = ref.read(connectionNotifierProvider(device)).value;
      if (mux == null) return;
      final resp = await mux.call('info');
      // The daemon going down still answers, and still says it.
      if (resp['ok'] == true && (resp['data'] as Map)['upgrading'] == null) {
        _over();
      }
    });
  }

  void _over() {
    if (!state) return;
    _window?.cancel();
    _ask?.cancel();
    state = false;
    for (final c in _waiting) {
      c.complete();
    }
    _waiting.clear();
    ref.invalidate(crewProvider(device));
  }
}
