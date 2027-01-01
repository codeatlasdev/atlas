import 'dart:async';
import 'dart:math' as math;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/legacy.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_sync.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/protocol/reply_error.dart';
import 'package:atlas_mobile/core/protocol/voice_verdict.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';
import 'package:atlas_mobile/features/crew/command_id.dart';
import 'package:atlas_mobile/features/crew/crew_sync_provider.dart';

/// Result of `crewmate_list`: whether the server is a crew server, its crewmates, and whether
/// the kill switch is on (`paused`: nothing runs, queues are held).
typedef CrewListResult = ({
  bool isCrewServer,
  String hostName,
  List<CrewmateEntry> crewmates,
  bool paused,
});

/// The `data` of a `crewmate_list` reply. `paused` is strictly a boolean `true`: a crew
/// server older than the kill switch sends nothing and must not look paused.
CrewListResult parseCrewList(Map<String, dynamic> data, String deviceName) => (
  isCrewServer: true,
  hostName: data['host_name'] as String? ?? deviceName,
  crewmates: [
    for (final b in (data['crewmates'] as List<dynamic>?) ?? const [])
      CrewmateEntry.fromJson((b as Map).cast()),
  ],
  paused: data['paused'] == true,
);

/// Whether hostd push [e] changes what `crewmate_list` answers (a task, a profile, a crewmate's status
/// or the pause state): the Crew tab re-reads the list on these.
bool isCrewListPush(Map<String, dynamic> e) {
  final ev = e['ev'] as String? ?? '';
  return ev == 'crewmate_task' ||
      ev == 'crewmate_updated' ||
      ev == 'crewmate_approval_unanswered' ||
      ev == 'crew_paused' ||
      ev == 'group_changed' ||
      ev.startsWith('agent_status');
}

/// Pauses (cancels running tasks, holds the queues) or resumes a crew server (`crew_pause` /
/// `crew_resume`, `Act` scope). Throws with the server's message when it refuses.
Future<void> setCrewPaused(WidgetRef ref, MacDevice device, bool paused) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call(paused ? 'crew_pause' : 'crew_resume', {});
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  ref.invalidate(crewProvider(device));
}

/// Pauses, resumes (restores, when archived) or archives one crewmate (`crewmate_pause` / `crewmate_resume` /
/// `crewmate_archive`, `Act` scope) and returns its new status as the server says it. The list follows at once
/// and on every other client by `crewmate_updated`. Throws [DeviceUnavailable] when the computer cannot be
/// reached and a [HostRefusal] with the server's own text when it refuses.
Future<String> setCrewmateStatus(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  CrewmateStatusAction action,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call(action.command, {'id': crewmateId});
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(crewProvider(device));
  return (resp['data'] as Map?)?['status'] as String? ?? '';
}

/// The `action_hash` an answer to [approval] carries: the hash of the call it was shown, and only for a server that
/// reports `approval_records` ([info] is null while its capabilities are unknown).
String? approvalHashToSend(HostInfo? info, CrewmatePendingApproval approval) =>
    info?.hasApprovalRecords == true ? approval.actionHash : null;

/// Whether [device] is a crew server that has crewmate statuses (`info.caps` lists `crewmate_status`): the
/// menu offers the actions only then; an older server has neither the commands nor the status.
final crewmateStatusSupportedProvider = Provider.autoDispose
    .family<bool, MacDevice>(
      (ref, device) =>
          ref.watch(hostInfoProvider(device)).value?.hasCrewmateStatus ?? false,
    );

/// One crewmate with where it lives: what the Crew tab lists.
typedef CrewEntry = ({
  CrewmateEntry crewmate,
  MacDevice device,
  String hostName,
  bool online,
});

/// Answers a pending tool approval of a crewmate (`agent_approve` on its pane): [allow] with a [scope] (this call,
/// or the same kind of call for the rest of the task) or a deny, and an optional [comment] that reaches the agent.
/// Throws [DeviceUnavailable] when the computer cannot be reached and a [HostRefusal] when hostd refuses (a phone
/// paired without the approve scope, a request already answered): the approval stays pending and the caller says so.
Future<void> answerApproval(
  WidgetRef ref,
  MacDevice device,
  CrewmatePendingApproval approval,
  bool allow, {
  ApprovalScope scope = ApprovalScope.once,
  String? comment,
}) async {
  final mux = await requireMuxOf(ref, device);
  // The hash of the call that was shown goes along only to a server that reports it knows it.
  final info = await ref
      .read(hostInfoProvider(device).future)
      .then<HostInfo?>((i) => i, onError: (_) => null);
  final resp = await withCommandId(
    'approve:${approval.paneKey}:${approval.req}',
    (commandId) => mux.call('agent_approve', {
      ...approvalAnswerArgs(
        pane: approval.paneKey,
        req: approval.req,
        allow: allow,
        scope: scope,
        rail: approval.rail,
        comment: comment,
        actionHash: approvalHashToSend(info, approval),
        // Allow is only reachable once the whole input is on screen: the digest hostd gave names what was shown.
        inputSha256: approval.inputOmitted?.sha256,
      ),
      'command_id': commandId,
    }),
  );
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
}

/// The whole input of the held call `req` of `pane` (`agent_approval_input`): what its event left out because it was too large
/// to keep in the ring of events. Read-only; a request that was answered is refused. Throws like [answerApproval].
Future<Object?> loadApprovalInput(
  WidgetRef ref,
  MacDevice device,
  String pane,
  String req,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('agent_approval_input', {
    'pane': pane,
    'req': req,
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  return (resp['data'] as Map)['tool_input'];
}

/// Sends what was heard for a pending approval (`agent_approve_voice`) and returns hostd's verdict. The phone
/// never decides what the words mean: a [VoiceVerdictKind.allow] / [VoiceVerdictKind.deny] means hostd already
/// answered; every other verdict decided nothing. Throws like [answerApproval].
Future<VoiceVerdict> answerApprovalByVoice(
  WidgetRef ref,
  MacDevice device,
  CrewmatePendingApproval approval,
  String transcript,
  String lang,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('agent_approve_voice', {
    'pane': approval.paneKey,
    'req': approval.req,
    'transcript': transcript,
    'lang': lang,
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  final verdict = VoiceVerdict.fromJson(resp['data']);
  if (verdict.kind.decided) ref.invalidate(crewProvider(device));
  return verdict;
}

/// Sends what was heard for the card a task waits on (`crewmate_action_answer_voice`) and returns hostd's
/// verdict; a [VoiceVerdictKind.choice] means hostd already answered the card with that option.
Future<VoiceVerdict> answerActionByVoice(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  String taskId,
  String transcript,
  String lang,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crewmate_action_answer_voice', {
    'id': crewmateId,
    'task': taskId,
    'transcript': transcript,
    'lang': lang,
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  final verdict = VoiceVerdict.fromJson(resp['data']);
  if (verdict.kind.decided) {
    ref.invalidate(crewmateTasksProvider((device, crewmateId)));
    ref.invalidate(crewProvider(device));
  }
  return verdict;
}

/// Switches a crewmate's permission mode (`crewmate_set_approval`, `approve` scope). Returns the crewmate as hostd
/// now shows it. Throws [DeviceUnavailable] when the computer cannot be reached and a [HostRefusal] (coded:
/// `crew.approval.*`) when hostd refuses. Every client sees the change at once through `crewmate_updated`.
Future<CrewmateEntry> setCrewmateMode(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  PermissionMode mode, {
  bool? allowFullBypass,
}) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crewmate_set_approval', {
    'id': crewmateId,
    'mode': wireMode(mode, allowFullBypass),
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(crewProvider(device));
  return CrewmateEntry.fromJson((resp['data'] as Map).cast<String, dynamic>());
}

/// Turns a crewmate's containers on or off (`crewmate_limits_set`, `act` scope): its own rootless Docker, started when a task
/// needs it. Throws a [HostRefusal] when hostd refuses (a server without one Linux user per crewmate).
Future<void> setCrewmateContainers(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  bool on,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('crewmate_limits_set', {
    'id': crewmateId,
    'containers': on,
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(crewProvider(device));
}

/// Answers the card a task is parked on (`refused` / `prove_ui`: `retry` or `override`) from the list; the list
/// follows by the `crewmate_task` push. Throws a [StateError] with the server's message when it refuses.
Future<void> answerWaitingAction(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  CrewmateWaitingTask task,
  String value,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await withCommandId(
    'action:$crewmateId:${task.id}',
    (commandId) => mux.call('crewmate_action_answer', {
      'id': crewmateId,
      'task': task.id,
      'value': value,
      'command_id': commandId,
    }),
  );
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
}

/// Every computer that can host crewmates: the paired Macs (one may be a crew server
/// itself) and the crew servers each Mac's desktop knows, reached through that Mac.
/// In the demo, the demo computer stands in for the paired ones (as on the home).
final crewDevicesProvider = FutureProvider.autoDispose<List<MacDevice>>((
  ref,
) async {
  final macs = ref.watch(demoModeProvider)
      ? const [demoDevice]
      : await ref.watch(pairedDevicesProvider.future);
  final out = <MacDevice>[...macs];
  for (final mac in macs) {
    final mux = ref.watch(connectionNotifierProvider(mac)).value;
    if (mux == null) continue;
    final resp = await mux.call('crew_servers');
    if (resp['ok'] != true) continue; // an older Mac without the relay
    final servers = (resp['data'] as Map)['servers'] as List<dynamic>? ?? [];
    for (final s in servers.cast<Map<dynamic, dynamic>>()) {
      final id = s['id'] as String;
      out.add(MacDevice.crew(mac, id, s['name'] as String? ?? id));
    }
  }
  return out;
});

/// Riverpod retries a provider that threw (10 times, 0.2 s to 6.4 s) and reports it as loading meanwhile. A
/// computer that is off or on another protocol is not a one-off: the connection already retries on its own
/// backoff and `requireMux` waits for it, so a retry here only keeps the tab on a spinner for about 45 s
/// before it says why (and a protocol mismatch would never be fixed by one). Say it at once. So is a refusal
/// ([HostRefusal]: the device lacks a scope, the role is too low): hostd would say the same ten times.
Duration? noRetryWhenUnavailable(int count, Object error) =>
    error is DeviceUnavailable || error is HostRefusal
    ? null
    : ProviderContainer.defaultRetry(count, error);

/// hostd's own answer to a crew command on a computer that is no crew server (`crew::handle` in
/// crates/atlas-host, the `!hub.crew_host` branch; a crew server reached through a Mac relays it unchanged).
/// The ONE error that means "this computer has no crew"; any other failure is a failure.
const notCrewServerError =
    // i18n-ignore: hostd's own English answer, matched as written
    'this computer is not a crew server (atlas crew install)';

/// Whether [error] is a hostd too old to know [command] (serde's "unknown variant `command`": an Atlas from before
/// the feature). For an optional feature such as the crew this means "not here", not a failure.
bool isUnknownCommand(String? error, String command) =>
    error != null &&
    error.contains('unknown variant') &&
    error.contains('`$command`');

/// Loads crewmates from a device. `isCrewServer: false` when hostd answers [notCrewServerError] (a hostd
/// without ATLAS_CREW_HOST=1) or does not know `crewmate_list` at all (an Atlas from before the crew). A
/// computer that is not reachable yet, is offline, speaks another protocol, or
/// refuses is an `AsyncError` ([DeviceUnavailable] or a [HostRefusal] with the server's code and text), never an empty
/// crew: a screen shows "Reaching…", "Can't reach" or the error, not "No crew yet".
final crewProvider = AsyncNotifierProvider.autoDispose
    .family<CrewNotifier, CrewListResult, MacDevice>(
      CrewNotifier.new,
      retry: noRetryWhenUnavailable,
    );

class CrewNotifier extends AsyncNotifier<CrewListResult> {
  CrewNotifier(this.device);
  final MacDevice device;

  @override
  Future<CrewListResult> build() async {
    // Re-fetch on push events for this device.
    ref.listen(devicePushEventsProvider(device), (_, ev) {
      if (!ev.hasValue) return;
      final e = ev.value!;
      // A task push of a computer that keeps a cursor says what changed (`crew_sync` reads it): not a reason to read
      // every crewmate again for each step.
      if (e['ev'] == 'crewmate_task' &&
          ref.read(crewSyncProvider(device)) != null) {
        return;
      }
      if (isCrewListPush(e)) ref.invalidateSelf();
    });
    // The cursor before the list: a change that races the read is delivered twice, never lost.
    await ref.read(crewSyncProvider(device).notifier).begin();
    final mux = await requireMux(ref, device);
    final resp = await mux.call('crewmate_list', {});
    if (resp['ok'] != true) {
      final error = resp['error'] as String?;
      if (error == notCrewServerError ||
          isUnknownCommand(error, 'crewmate_list')) {
        return (
          isCrewServer: false,
          hostName: device.name,
          crewmates: const <CrewmateEntry>[],
          paused: false,
        );
      }
      throw HostRefusal.fromReply(resp);
    }
    return parseCrewList(
      (resp['data'] as Map).cast<String, dynamic>(),
      device.name,
    );
  }

  /// A `crew_sync` delta applied to the list the phone holds: the changed rows replaced, the removed ones gone.
  void patch(List<CrewmateEntry> changed, List<String> removed, bool? paused) {
    final held = state.value;
    if (held == null) return;
    state = AsyncData((
      isCrewServer: held.isCrewServer,
      hostName: held.hostName,
      crewmates: mergeById(held.crewmates, changed, (c) => c.id, removed),
      paused: paused ?? held.paused,
    ));
  }
}

/// Whether hostd push [e] is a task change for [crewmateId]. The shape is hostd's real
/// `crewmate_task` event (contract fixture `testdata/crew/crewmate_task_event.json`): a
/// flat `crewmate_id`, not a nested object (reading a nested one never matched, so a
/// crewmate's task list refreshed only in the demo).
bool isTaskPushFor(Map<String, dynamic> e, String crewmateId) =>
    e['ev'] == 'crewmate_task' && e['crewmate_id'] == crewmateId;

/// How long a crewmate's thread stays loaded after its chat closes: opening it again shows it on the first frame
/// (and the screen reads it again behind it) instead of a spinner.
const crewThreadKeepAlive = Duration(minutes: 5);

/// Loads tasks for a single crewmate. A task push of a computer that keeps a cursor (`crew_sync`) does not read them
/// again: the pull merges the changed task in ([CrewTasksNotifier.merge]).
final crewmateTasksProvider = AsyncNotifierProvider.autoDispose
    .family<CrewTasksNotifier, List<CrewmateTask>, (MacDevice, String)>(
      CrewTasksNotifier.new,
      retry: noRetryWhenUnavailable,
    );

class CrewTasksNotifier extends AsyncNotifier<List<CrewmateTask>> {
  CrewTasksNotifier(this.arg);
  final (MacDevice, String) arg;

  @override
  Future<List<CrewmateTask>> build() async {
    final (device, crewmateId) = arg;
    ref.listen(devicePushEventsProvider(device), (_, ev) {
      if (ev.hasValue &&
          isTaskPushFor(ev.value!, crewmateId) &&
          ref.read(crewSyncProvider(device)) == null) {
        ref.invalidateSelf();
      }
    });
    // Its changed tasks come whole while this thread is open.
    final sync = ref.read(crewSyncProvider(device).notifier);
    sync.watching.add(crewmateId);
    ref.onDispose(() => sync.watching.remove(crewmateId));
    // Kept after the chat closes, for a while; a failed read is not kept (the next open tries again).
    final link = ref.keepAlive();
    Timer? expiry;
    ref.onCancel(() => expiry = Timer(crewThreadKeepAlive, link.close));
    ref.onResume(() => expiry?.cancel());
    ref.onDispose(() => expiry?.cancel());
    try {
      final mux = await requireMux(ref, device);
      final resp = await mux.call('crewmate_tasks', {
        'id': crewmateId,
        'limit': 50,
      });
      if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
      final data = (resp['data'] as Map).cast<String, dynamic>();
      return [
        for (final t in (data['tasks'] as List<dynamic>?) ?? const [])
          CrewmateTask.fromJson((t as Map).cast()),
      ];
    } catch (_) {
      link.close();
      rethrow;
    }
  }

  /// The tasks a `crew_sync` delta carried, in place of the ones held with the same id.
  void merge(List<CrewmateTask> changed) {
    final held = state.value;
    if (held == null) return;
    state = AsyncData(mergeTasks(held, changed, (t) => t.id, (t) => t.ts));
  }
}

/// The bytes of one image sent with a task, fetched from the crew server (`crewmate_attachment`, in pieces) and
/// kept for the session: the thread rebuilds on every push and an image is up to ten round trips. Not
/// auto-disposed, so scrolling a bubble away and back never fetches again; a failure is an `AsyncError` the
/// bubble shows on that image, and `invalidate` retries it.
final taskImageProvider =
    FutureProvider.family<
      LoadedImage,
      (MacDevice device, String crewmateId, String taskId, String name)
    >((ref, arg) async {
      final (device, crewmateId, taskId, name) = arg;
      // Offline: an error the bubble shows with a retry, not a crash or a hole.
      final mux = await requireMux(ref, device);
      final host = await ref.watch(hostInfoProvider(device).future);
      return fetchAttachment(
        mux.call,
        crewmateId: crewmateId,
        taskId: taskId,
        name: name,
        // A file may be as large as the computer takes; what a tool captured, as large as hostd keeps.
        maxBytes: math.max(maxPictureBytes, host.limits.crewFileBytes),
      );
    });

/// Accumulates pending computer invites from push events and on-connect fetch.
final computerInvitesProvider =
    StateNotifierProvider<ComputerInvitesNotifier, List<ComputerInvite>>(
      (_) => ComputerInvitesNotifier(),
    );

class ComputerInvitesNotifier extends StateNotifier<List<ComputerInvite>> {
  ComputerInvitesNotifier() : super(const []);

  void add(ComputerInvite invite) {
    if (state.any((i) => i.url == invite.url)) return;
    state = [...state, invite];
  }

  void remove(String url) {
    state = [
      for (final i in state)
        if (i.url != url) i,
    ];
  }
}

/// An invite to add a crew server, with the computer that holds it (the one to tell when it is dismissed).
typedef PendingInvite = ({MacDevice device, ComputerInvite invite});

/// The invites waiting on every computer this phone reaches (`mobile_invites`, `Read` scope), fetched when the
/// connection comes up. The `computer_invite` push only reaches a phone that is connected at that moment;
/// an invite made while the phone was off or out of range was lost until this existed. A computer that is
/// offline or answers an error adds nothing and never hides the others.
final pendingInvitesProvider = FutureProvider.autoDispose<List<PendingInvite>>((
  ref,
) async {
  final devices = await ref.watch(crewDevicesProvider.future);
  final found = await Future.wait([
    for (final device in devices.where((d) => !isDemo(d)))
      _invitesOf(ref, device),
  ]);
  return [for (final list in found) ...list];
});

Future<List<PendingInvite>> _invitesOf(Ref ref, MacDevice device) async {
  try {
    final mux = await ref.watch(connectionNotifierProvider(device).future);
    if (mux == null) return const [];
    final resp = await mux.call('mobile_invites');
    if (resp['ok'] != true) return const [];
    return [
      for (final i in ((resp['data'] as Map)['invites'] as List?) ?? const [])
        (
          device: device,
          invite: ComputerInvite(
            url: (i as Map)['url'] as String? ?? '',
            name: i['name'] as String? ?? '',
          ),
        ),
    ].where((p) => p.invite.url.isNotEmpty).toList();
  } on Object {
    return const [];
  }
}

/// Turn the watch of one pull request on or off (`crewmate_pr_watch`); the server's words when it refuses.
Future<Object?> setPrWatch(
  WidgetRef ref,
  MacDevice device,
  String crewmateId,
  String repo,
  int number,
  bool enabled,
) async {
  try {
    final mux = await requireMuxOf(ref, device);
    final resp = await mux.call('crewmate_pr_watch', {
      'crewmate': crewmateId,
      'repo': repo,
      'number': number,
      'enabled': enabled,
    });
    if (resp['ok'] != true) {
      return HostRefusal.fromReply(resp);
    }
    ref.invalidate(crewProvider(device));
    return null;
  } catch (e) {
    return e;
  }
}
