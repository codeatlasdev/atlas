/// The organization commands of the phone (#698), all `Act` scope: teams, a crewmate's team, manager and charter, a
/// group's mission. Policy (a team's rules, the delegation pairs an edge does not imply) is never written from a
/// phone. Each call re-reads the lists at once; every other client learns of it by `group_changed` and
/// `crewmate_updated`. Throws [DeviceUnavailable] when the computer cannot be reached and a [HostRefusal] with the
/// server's own text when it refuses.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_org_models.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// Whether [device] is a crew server that has teams, charters and `reports_to`: the screens offer them only then.
final orgSupportedProvider = Provider.autoDispose.family<bool, MacDevice>(
  (ref, device) => ref.watch(hostInfoProvider(device)).value?.hasOrg ?? false,
);

Future<Map<String, dynamic>> _call(
  WidgetRef ref,
  MacDevice device,
  String cmd,
  Map<String, Object?> args,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call(cmd, args);
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(crewProvider(device));
  ref.invalidate(crewGroupsProvider(device));
  final data = resp['data'];
  return data is Map ? data.cast<String, dynamic>() : const {};
}

Future<void> createTeam(
  WidgetRef ref,
  MacDevice device,
  String groupId,
  String name, {
  String? mission,
}) async {
  await _call(ref, device, 'team_create', {
    'group': groupId,
    'name': name,
    if (mission != null && mission.isNotEmpty) 'mission': mission,
  });
}

/// Renames a team and/or changes its mission; `mission: ''` takes it off (sent as `null`).
Future<void> updateTeam(
  WidgetRef ref,
  MacDevice device,
  String teamId, {
  String? name,
  String? mission,
}) async {
  await _call(ref, device, 'team_update', {
    'id': teamId,
    'name': ?name,
    if (mission != null) 'mission': mission.isEmpty ? null : mission,
  });
}

Future<void> deleteTeam(WidgetRef ref, MacDevice device, String teamId) async {
  await _call(ref, device, 'team_delete', {'id': teamId});
}

/// A group's mission; `''` takes it off.
Future<void> setGroupMission(
  WidgetRef ref,
  MacDevice device,
  String groupId,
  String mission,
) async {
  await _call(ref, device, 'group_update', {'id': groupId, 'mission': mission});
}

/// Changes where a crewmate sits: only the keys given change. A key given as an empty string takes it off, a
/// [charter] of null leaves it, an empty one takes it off.
Future<void> setCrewmateOrg(
  WidgetRef ref,
  MacDevice device,
  String crewmateId, {
  String? team,
  String? reportsTo,
  OrgCharter? charter,
}) async {
  await _call(ref, device, 'crewmate_org_set', {
    'id': crewmateId,
    if (team != null) 'team': team.isEmpty ? null : team,
    if (reportsTo != null) 'reports_to': reportsTo.isEmpty ? null : reportsTo,
    if (charter != null) 'charter': charter.isEmpty ? null : charter.toJson(),
  });
}

/// The charter a person typed: one path per line for what it owns; blank fields are none.
OrgCharter charterOf(String mission, String owns, String escalation) =>
    OrgCharter(
      mission: mission.trim().isEmpty ? null : mission.trim(),
      owns: [
        for (final l in owns.split('\n'))
          if (l.trim().isNotEmpty) l.trim(),
      ],
      escalation: escalation.trim().isEmpty ? null : escalation.trim(),
    );
