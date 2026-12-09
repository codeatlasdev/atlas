/// Catching a phone up with a crew server by what changed (`crew_sync`, hostd's `crew::sync`, R12 #709): one cursor per
/// computer, kept while the app runs, and a pull that asks for the changed rows and tasks instead of reading every
/// crewmate and every task again, after a push of a task and after the phone was cut off or reconnected.
///
/// The cursor is taken before the crewmate list is read, so a change that races the read is delivered twice, never lost
/// (objects replace by id). A computer that does not know `crew_sync` (an older Atlas) is left alone: its lists are read
/// as they always were.
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_sync.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// The cursor of [device]'s last `crew_sync` answer (null until the first, and for a computer without it). Not disposed
/// with a screen: a phone back after an hour asks for what changed.
final crewSyncProvider =
    NotifierProvider.family<CrewSyncNotifier, String?, MacDevice>(
      CrewSyncNotifier.new,
    );

class CrewSyncNotifier extends Notifier<String?> {
  CrewSyncNotifier(this.device);
  final MacDevice device;

  /// The crewmates whose thread is open: their changed tasks come whole.
  final watching = <String>{};
  bool _unsupported = false;
  bool _pulling = false;
  bool _again = false;

  @override
  String? build() {
    ref.listen(devicePushEventsProvider(device), (_, ev) {
      if (!ev.hasValue || state == null) return;
      final name = ev.value!['ev'];
      // A task changed (the push says which, nothing more), or this phone was cut off: ask what changed.
      if (name == 'crewmate_task' || name == 'crew_resync') unawaited(pull());
    });
    // A new link (the app was away, the network changed): what was missed is one `crew_sync` away.
    ref.listen(connectionNotifierProvider(device), (prev, next) {
      final mux = next.value;
      if (state != null && mux != null && !identical(prev?.value, mux)) {
        unawaited(pull());
      }
    });
    return null;
  }

  /// Whether this computer keeps a cursor for the phone: its pushes of a task say what changed, and are not a reason to
  /// read the lists again.
  bool get active => state != null;

  /// Take the first cursor, before the lists are read. Does nothing once there is one, or for a computer without it.
  Future<void> begin() async {
    if (state != null || _unsupported) return;
    try {
      final mux = await requireMux(ref, device);
      final resp = await mux.call('crew_sync', {});
      if (!ref.mounted) return;
      if (resp['ok'] != true) {
        final error = resp['error'] as String?;
        if (error == notCrewServerError ||
            isUnknownCommand(error, 'crew_sync')) {
          _unsupported = true;
        }
        return;
      }
      final r = SyncReply.tryParse(resp['data']);
      if (r != null) state = r.cursor;
    } on Object {
      // Not reachable yet: the list says so, and the next read tries again.
    }
  }

  /// Ask what changed after the cursor and apply it to the lists the phone holds. Calls that arrive while one runs are
  /// folded into one more.
  Future<void> pull() async {
    if (state == null) return;
    if (_pulling) {
      _again = true;
      return;
    }
    _pulling = true;
    try {
      do {
        _again = false;
        await _pullOnce();
      } while (_again && ref.mounted);
    } on Object {
      // Unreachable: the list says so, and the cursor stays for the reconnect.
    } finally {
      _pulling = false;
    }
  }

  Future<void> _pullOnce() async {
    final mux = await requireMux(ref, device);
    while (ref.mounted) {
      final resp = await mux.call('crew_sync', {
        'since': state,
        'watch': watching.take(8).toList(),
      });
      if (!ref.mounted) return;
      if (resp['ok'] != true) return;
      final r = SyncReply.tryParse(resp['data']);
      switch (r) {
        case null:
          return;
        case SyncUnchanged():
          state = r.cursor;
          return;
        case SyncSnapshot():
          // hostd restarted, or the cursor is older than what it keeps: read everything as before.
          state = r.cursor;
          _reloadAll();
          return;
        case SyncDelta():
          _apply(r);
          state = r.cursor;
          if (!r.more) return;
      }
    }
  }

  void _reloadAll() {
    ref.invalidate(crewProvider(device));
    for (final id in watching) {
      ref.invalidate(crewmateTasksProvider((device, id)));
    }
  }

  void _apply(SyncDelta d) {
    if (ref.read(crewProvider(device).exists)) {
      ref
          .read(crewProvider(device).notifier)
          .patch(
            [for (final c in d.crewmates) CrewmateEntry.fromJson(c)],
            d.removed,
            d.paused,
          );
    }
    final byCrewmate = <String, List<CrewmateTask>>{};
    for (final t in d.tasks) {
      final id = t['crewmate_id'];
      final task = t['task'];
      if (id is! String || task is! Map) continue;
      (byCrewmate[id] ??= []).add(CrewmateTask.fromJson(task.cast()));
    }
    for (final MapEntry(key: id, value: tasks) in byCrewmate.entries) {
      final p = crewmateTasksProvider((device, id));
      if (ref.read(p.exists)) ref.read(p.notifier).merge(tasks);
    }
    for (final id in d.tasksChanged) {
      final p = crewmateTasksProvider((device, id));
      if (ref.read(p.exists)) ref.invalidate(p);
    }
    if (d.groups.isNotEmpty && ref.read(crewGroupsProvider(device).exists)) {
      ref.invalidate(crewGroupsProvider(device));
    }
  }
}
