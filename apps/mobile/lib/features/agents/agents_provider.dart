import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/agent_approval.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart'
    show noRetryWhenUnavailable;
import 'package:atlas_mobile/core/protocol/permission_mode.dart';

/// Agents installed on [device] (`agent_integrations`), the ones whose hooks report to
/// Atlas first.
///
/// Throws when it cannot ([DeviceUnavailable] while not connected, a [StateError] with hostd's
/// message when it refuses, an older Atlas without the command included): an empty list means the
/// computer answered "none installed" and nothing else.
final installedAgentsProvider = FutureProvider.autoDispose
    .family<List<AgentIntegration>, MacDevice>(retry: noRetryWhenUnavailable, (
      ref,
      device,
    ) async {
      final mux = await requireMux(ref, device);
      final resp = await mux.call('agent_integrations');
      if (resp['ok'] != true) {
        throw HostRefusal.fromReply(resp, computer: true);
      }
      final all = [
        for (final a in (resp['data']['agents'] as List?) ?? const [])
          AgentIntegration.fromJson((a as Map).cast<String, dynamic>()),
      ];
      return [
        ...all.where((a) => a.state == 'ok'),
        ...all.where((a) => a.state != 'ok'),
      ];
    });

/// Installed agents whose hooks are off on [device]: their state never reaches Atlas. Throws like
/// [installedAgentsProvider].
final missingIntegrationsProvider = FutureProvider.autoDispose
    .family<List<AgentIntegration>, MacDevice>((ref, device) async {
      final all = await ref.watch(installedAgentsProvider(device).future);
      return all.where((a) => a.state == 'missing').toList();
    });

/// Tracks agent statuses for all panes on [device].
///
/// Initialises from `agent_status_all` then updates on `agent_status` pushes.
final agentStatusMapNotifierProvider = AsyncNotifierProvider.autoDispose
    .family<AgentStatusMapNotifier, Map<String, AgentStatus>, MacDevice>(
      AgentStatusMapNotifier.new,
    );

class AgentStatusMapNotifier extends AsyncNotifier<Map<String, AgentStatus>> {
  AgentStatusMapNotifier(this.device);
  final MacDevice device;

  /// Prompts waiting for an answer, by pane: those `agent_status_all` listed and the approval pushes since.
  /// A chat opened from a screen that already read them shows its banner on its first frame
  /// ([PendingApprovalNotifier] starts from here).
  final approvals = <String, AgentApproval>{};

  @override
  Future<Map<String, AgentStatus>> build() async {
    final mux = await ref.watch(connectionNotifierProvider(device).future);
    // The link is down: what was last known stays, the screens say it is old.
    if (mux == null) return state.value ?? {};

    // Listened before the read: what is pushed while it is under way is applied over its answer.
    List<Map<String, dynamic>>? early = [];
    ref.listen<AsyncValue<Map<String, dynamic>>>(
      devicePushEventsProvider(device),
      (_, next) => next.whenData((event) {
        if (early != null) {
          early!.add(event);
          return;
        }
        final map = {...?state.value};
        if (_apply(map, event)) state = AsyncData(map);
      }),
    );

    final resp = await mux.call('agent_status_all');
    // Never an empty map: that says the computer has no agent. What was read before stays with the error.
    if (resp['ok'] != true) {
      throw HostRefusal.fromReply(resp, computer: true);
    }
    final raw = resp['data']['panes'] as Map<String, dynamic>;
    final map = raw.map(
      (k, v) => MapEntry(k, AgentStatus.fromJson(v as Map<String, dynamic>)),
    );
    approvals.clear();
    for (final e in (resp['data']['pending_approvals'] as List?) ?? const []) {
      final m = (e as Map).cast<String, dynamic>();
      final pane = m['pane_key'] as String?;
      if (pane != null) approvals[pane] = AgentApproval.fromJson(m);
    }
    for (final event in early!) {
      _apply(map, event);
    }
    early = null;
    return map;
  }

  /// A push over [map] and [approvals]; false when it changes neither. The newest status wins.
  bool _apply(Map<String, AgentStatus> map, Map<String, dynamic> event) {
    final pane = event['pane_key'] as String?;
    if (pane == null) return false;
    switch (event['ev']) {
      case 'agent_approval':
        approvals[pane] = AgentApproval.fromJson(event);
        // Whoever lists who waits for an answer reads [approvals] again.
        return true;
      case 'agent_approval_done':
        approvals.remove(pane);
        return true;
      case 'agent_status':
        final status = AgentStatus.fromJson(
          event['status'] as Map<String, dynamic>,
        );
        if ((map[pane]?.updatedAt ?? 0) > status.updatedAt) return false;
        map[pane] = status;
        return true;
    }
    return false;
  }
}

/// Tracks the pending approval for a single agent pane.
///
/// Starts from `agent_status_all`'s `pending_approvals` (a prompt pushed before this
/// screen opened), then follows `agent_approval` / `agent_approval_done` pushes.
final pendingApprovalNotifierProvider = NotifierProvider.autoDispose
    .family<PendingApprovalNotifier, AgentApproval?, (MacDevice, String)>(
      PendingApprovalNotifier.new,
    );

class PendingApprovalNotifier extends Notifier<AgentApproval?> {
  PendingApprovalNotifier(this.arg);
  final (MacDevice, String) arg;
  MacDevice get device => arg.$1;
  String get paneKey => arg.$2;

  /// A push about this pane arrived: it is newer than anything a read under way can say.
  bool _pushed = false;

  @override
  AgentApproval? build() {
    ref.watch(connectionNotifierProvider(device));
    _pushed = false;
    ref.listen<AsyncValue<Map<String, dynamic>>>(
      devicePushEventsProvider(device),
      (_, next) {
        next.whenData((event) {
          final ev = event['ev'] as String?;
          final pk = event['pane_key'] as String?;
          if (pk != paneKey) return;
          if (ev == 'agent_approval') {
            _pushed = true;
            state = AgentApproval.fromJson(event);
          } else if (ev == 'agent_approval_done') {
            _pushed = true;
            state = null;
          }
        });
      },
    );
    _seed();
    // Already read by a screen of this computer (the project list, the inbox): there from the first frame.
    final statuses = agentStatusMapNotifierProvider(device);
    return ref.read(statuses.exists)
        ? ref.read(statuses.notifier).approvals[paneKey]
        : null;
  }

  Future<void> _seed() async {
    final mux = await ref.read(connectionNotifierProvider(device).future);
    if (mux == null || !ref.mounted) return;
    final resp = await mux.call('agent_status_all');
    if (!ref.mounted || resp['ok'] != true || _pushed) return;
    for (final e in (resp['data']['pending_approvals'] as List?) ?? const []) {
      final m = (e as Map).cast<String, dynamic>();
      if (m['pane_key'] == paneKey) state = AgentApproval.fromJson(m);
    }
  }
}
