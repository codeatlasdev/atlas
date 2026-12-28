/// The run events and the attention list of the crew servers, as providers (N2): what each task's tool calls look
/// like while it runs and after, and what needs a person across every crewmate.
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_prs.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';

/// How far the person had seen each task's run when they last looked away: kept while the app runs, so coming back to
/// a chat that was closed still says what happened.
final runSeenProvider = Provider<Map<(MacDevice, String), int>>((_) => {});

/// The run state of every task of [device] this phone has seen, by task id. Filled by the `crew_run` pushes (the
/// connection asks for them with `push_wants`); a number that skips, or a task that ran before the phone opened,
/// is read back with `crew_run_since`.
final crewRunProvider = NotifierProvider.autoDispose
    .family<CrewRunNotifier, Map<String, RunState>, MacDevice>(
      CrewRunNotifier.new,
    );

class CrewRunNotifier extends Notifier<Map<String, RunState>> {
  CrewRunNotifier(this.device);
  final MacDevice device;

  /// Tasks being read back, and those that missed another push while it ran.
  final _resyncing = <String, Future<void>>{};
  final _regap = <String>{};

  @override
  Map<String, RunState> build() {
    ref.listen(devicePushEventsProvider(device), (_, ev) {
      if (!ev.hasValue) return;
      final line = ev.value!['ev'] == 'crew_run'
          ? RunLine.tryParse(ev.value)
          : null;
      if (line != null) unawaited(_onLine(line));
    });
    return const {};
  }

  Future<void> _onLine(RunLine line) async {
    final out = (state[line.taskId] ?? const RunState()).apply(line);
    if (!identical(out.state, state[line.taskId])) {
      state = {...state, line.taskId: out.state};
    }
    if (!out.gap) return;
    if (_resyncing.containsKey(line.taskId)) {
      _regap.add(line.taskId);
    } else {
      await resync(line.crewmateId, line.taskId);
    }
  }

  /// Read a task's events after what is held until none is left. A crew server without run events (it does not know
  /// the command) or one that fails leaves the task with the steps it always had.
  /// Asked again while it reads, it is the same read.
  Future<void> resync(String crewmateId, String taskId) =>
      _resyncing[taskId] ??= _read(crewmateId, taskId);

  Future<void> _read(String crewmateId, String taskId) async {
    try {
      final mux = await requireMux(ref, device);
      while (ref.mounted) {
        final held = state[taskId] ?? const RunState();
        final resp = await mux.call('crew_run_since', {
          'id': crewmateId,
          'task': taskId,
          'seq': held.seq,
        });
        if (!ref.mounted) return;
        if (resp['ok'] != true) {
          // Remember there is nothing to read: the thread does not ask again for this task.
          state = {...state, taskId: state[taskId] ?? const RunState()};
          return;
        }
        final next = held.applySince((resp['data'] as Map).cast());
        state = {...state, taskId: next};
        if (!next.more && !_regap.remove(taskId)) return;
      }
    } on Object {
      // keep what the pushes gave
    } finally {
      // ignore: unawaited_futures
      _resyncing.remove(taskId);
      _regap.remove(taskId);
    }
  }

  /// The person stops looking (the chat is left, the app goes to the background): remember how far they saw.
  void leave() {
    final marks = ref.read(runSeenProvider);
    for (final e in state.entries) {
      marks[(device, e.key)] = e.value.seq;
    }
  }

  /// The person is back to a running task: read what was missed and say it in one line.
  Future<void> comeBack(String crewmateId, String taskId) async {
    final mark = ref.read(runSeenProvider).remove((device, taskId));
    await resync(crewmateId, taskId);
    final held = state[taskId];
    if (!ref.mounted || mark == null || held == null) return;
    final away = held.since(mark);
    state = {
      ...state,
      taskId: held.copyWith(
        away: () => away.steps + away.pictures == 0 ? null : away,
      ),
    };
  }

  /// Read a task's events when the phone has none of them.
  void ensure(String crewmateId, String taskId) {
    if (!state.containsKey(taskId)) unawaited(resync(crewmateId, taskId));
  }
}

/// What needs a person on [device] (`crew_attention`, `Read` scope), oldest first, read again on every
/// `crew_attention` push. A computer that is no crew server, or an older one, has none (an empty list, never an
/// error); any other failure is an `AsyncError` the screen says and retries.
final crewAttentionProvider = FutureProvider.autoDispose
    .family<AttentionRead, MacDevice>(retry: noRetryWhenUnavailable, (
      ref,
      device,
    ) async {
      ref.listen(devicePushEventsProvider(device), (_, ev) {
        if (ev.hasValue && attentionPushCount(ev.value!) != null) {
          ref.invalidateSelf();
        }
      });
      final mux = await requireMux(ref, device);
      final resp = await mux.call('crew_attention', {});
      if (resp['ok'] != true) {
        final error = resp['error'] as String?;
        if (error == notCrewServerError ||
            isUnknownCommand(error, 'crew_attention')) {
          return (entries: const <AttentionEntry>[], readAt: DateTime.now());
        }
        throw HostRefusal.fromReply(resp);
      }
      final entries = parseAttention(resp['data']);
      if (entries == null) throw StateError('crew_attention: not a list');
      return (entries: entries, readAt: DateTime.now());
    });

/// The entries of one computer and when they were read (their ages count on from then).
typedef AttentionRead = ({List<AttentionEntry> entries, DateTime readAt});

/// An entry with the computer that holds it, the one to open its crewmate on.
typedef AttentionItem = ({
  MacDevice device,
  AttentionEntry entry,
  DateTime readAt,
});

/// What needs a person across every computer that lists it, oldest first. `loading` until every one answered or
/// failed; `error` names the first failure while the others' entries are still listed.
final crewAttentionAllProvider =
    Provider.autoDispose<
      ({List<AttentionItem> items, bool loading, Object? error})
    >((ref) {
      final devices = ref.watch(crewDevicesProvider).value ?? const [];
      final items = <AttentionItem>[];
      var loading = ref.watch(crewDevicesProvider).isLoading;
      Object? error;
      for (final d in devices) {
        final a = ref.watch(crewAttentionProvider(d));
        loading = loading || a.isLoading;
        if (a.hasError) error ??= a.error;
        final v = a.value;
        if (v != null) {
          items.addAll([
            for (final e in v.entries) (device: d, entry: e, readAt: v.readAt),
          ]);
        }
      }
      items.sort((a, b) => a.entry.since.compareTo(b.entry.since));
      return (items: items, loading: loading, error: error);
    });

/// Merge one pull request at the head the person was shown (`crew_prs_merge`, `approve` scope).
Future<({String outcome, String code, String detail, Object? error})> mergePr(
  WidgetRef ref,
  MacDevice device,
  ReadyPr pr,
) async {
  try {
    final mux = await requireMuxOf(ref, device);
    final resp = await mux.call('crew_prs_merge', {
      'prs': [
        {'url': pr.url, 'head': pr.head},
      ],
      'dry_run': false,
    });
    if (resp['ok'] != true) {
      return (
        outcome: 'blocked',
        code: 'error',
        detail: '',
        error: HostRefusal.fromReply(resp),
      );
    }
    final r = ((resp['data'] as Map)['results'] as List).first as Map;
    return (
      outcome: r['outcome'] as String? ?? 'blocked',
      code: r['code'] as String? ?? '',
      detail: r['detail'] as String? ?? '',
      error: null,
    );
  } catch (e) {
    return (outcome: 'blocked', code: 'error', detail: '', error: e);
  }
}

/// Have the server ask GitHub about every candidate again (`crew_prs_ready`); the server's words when it refuses.
Future<Object?> askPrsAgain(WidgetRef ref, MacDevice device) async {
  try {
    final mux = await requireMuxOf(ref, device);
    final resp = await mux.call('crew_prs_ready', {});
    return resp['ok'] == true ? null : HostRefusal.fromReply(resp);
  } catch (e) {
    return e;
  }
}

/// Put the entry away: each of its tasks is acknowledged (`crew_attention_dismiss`); the server's words when it refuses.
Future<Object?> dismissPrs(
  WidgetRef ref,
  MacDevice device,
  List<ReadyPr> prs,
) async {
  try {
    final mux = await requireMuxOf(ref, device);
    for (final p in prs) {
      final resp = await mux.call('crew_attention_dismiss', {
        'id': p.crewmateId,
        'task': p.taskId,
      });
      if (resp['ok'] != true) {
        return HostRefusal.fromReply(resp);
      }
    }
    return null;
  } catch (e) {
    return e;
  }
}
