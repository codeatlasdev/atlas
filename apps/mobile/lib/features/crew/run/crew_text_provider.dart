/// The reply of each running task as hostd writes it (`crew_text`, R12 #709), as a provider: what the thread shows under
/// the tool rows while the crewmate is still writing. Filled by the `crew_text` pushes (the connection asks for them with
/// `push_wants`); a chunk that skips, or a reply already half written when the thread opens, is read back with
/// `crew_text_since`. Gone when the task settles: the task's own reply replaces it.
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_text.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';

/// The text of every running task of [device] this phone has heard, by task id.
final crewTextProvider = NotifierProvider.autoDispose
    .family<CrewTextNotifier, Map<String, TaskText>, MacDevice>(
      CrewTextNotifier.new,
    );

class CrewTextNotifier extends Notifier<Map<String, TaskText>> {
  CrewTextNotifier(this.device);
  final MacDevice device;

  /// Tasks being read back.
  final _resyncing = <String>{};

  @override
  Map<String, TaskText> build() {
    ref.listen(devicePushEventsProvider(device), (_, ev) {
      if (!ev.hasValue) return;
      final e = ev.value!;
      switch (e['ev']) {
        case 'crew_text':
          final chunk = TextChunk.tryParse(e);
          if (chunk != null) unawaited(_onChunk(chunk));
        case 'crewmate_task':
          // The task settled: its reply replaces what was written.
          final task = e['task'];
          final taskId = task is Map ? task['id'] : null;
          final settled =
              task is Map &&
              (task['state'] == 'done' ||
                  task['state'] == 'failed' ||
                  task['state'] == 'cancelled');
          if (settled && taskId is String && state.containsKey(taskId)) {
            state = {...state}..remove(taskId);
          }
      }
    });
    return const {};
  }

  Future<void> _onChunk(TextChunk chunk) async {
    final held = state[chunk.taskId];
    final out = (held ?? const TaskText()).apply(chunk);
    if (!identical(out.state, held)) {
      state = {...state, chunk.taskId: out.state};
    }
    if (out.gap) await resync(chunk.crewmateId, chunk.taskId, chunk.messageId);
  }

  /// Read what hostd holds of a running task's text from where the phone is. A crew server without the command, or
  /// one that fails, leaves the text as the pushes gave it.
  Future<void> resync(
    String crewmateId,
    String taskId, [
    String? messageId,
  ]) async {
    if (!_resyncing.add(taskId)) return;
    try {
      final mux = await requireMux(ref, device);
      while (ref.mounted) {
        final held = state[taskId];
        final resp = await mux.call('crew_text_since', {
          'id': crewmateId,
          'task': taskId,
          'message': ?messageId,
          if (messageId != null)
            'offset': (held ?? const TaskText()).heldOf(messageId),
        });
        if (!ref.mounted || resp['ok'] != true) return;
        final data = (resp['data'] as Map).cast<String, dynamic>();
        final next = (held ?? const TaskText()).applySince(data);
        state = {...state};
        if (next == null) {
          state.remove(taskId);
        } else {
          state[taskId] = next;
        }
        if (data['more'] != true) return;
        final messages = (data['messages'] as List?) ?? const [];
        if (messages.isNotEmpty) {
          messageId = (messages.last as Map)['message_id'] as String?;
        }
      }
    } on Object {
      // keep what the pushes gave
    } finally {
      _resyncing.remove(taskId);
    }
  }

  /// Read a task's text when the phone has none of it (the thread opened while the reply is written).
  void ensure(String crewmateId, String taskId) {
    if (!state.containsKey(taskId)) unawaited(resync(crewmateId, taskId));
  }
}
